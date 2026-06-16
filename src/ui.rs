use crate::app::{fmt_time, truncate, App, View, TOPICS};
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{
    Block, Borders, Clear, Gauge, List, ListItem, ListState, Paragraph, Wrap,
};
use ratatui::Frame;

const ACCENT: Color = Color::Rgb(0xff, 0x7a, 0x59); // warm coral
const DIM: Color = Color::Rgb(0x80, 0x80, 0x80);
const MUTED: Color = Color::Rgb(0xb0, 0xb0, 0xb0);

pub fn draw(f: &mut Frame, app: &App) {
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
    draw_body(f, app, chunks[1]);
    draw_player(f, app, chunks[2]);
    draw_status(f, app, chunks[3]);

    if app.show_help {
        draw_help(f, area);
    }
}

fn draw_header(f: &mut Frame, app: &App, area: Rect) {
    let tab = |label: &str, v: View| {
        let selected = app.view == v && app.detail.is_none();
        if selected {
            Span::styled(
                format!(" {label} "),
                Style::default()
                    .fg(Color::Black)
                    .bg(ACCENT)
                    .add_modifier(Modifier::BOLD),
            )
        } else {
            Span::styled(format!(" {label} "), Style::default().fg(MUTED))
        }
    };

    let tabs = Line::from(vec![
        Span::styled("  curlypod ", Style::default().fg(ACCENT).add_modifier(Modifier::BOLD)),
        Span::raw("  "),
        tab("1·Discover", View::Discover),
        Span::raw(" "),
        tab("2·Library", View::Library),
        Span::raw(" "),
        tab("3·Queue", View::Queue),
    ]);

    // Second line: topic chips, breadcrumb, or search box.
    let second = if app.searching {
        Line::from(vec![
            Span::styled("  search: ", Style::default().fg(ACCENT)),
            Span::styled(
                format!("{}▏", app.search_input),
                Style::default().fg(Color::White).add_modifier(Modifier::BOLD),
            ),
        ])
    } else if let Some(p) = &app.detail {
        Line::from(vec![
            Span::styled("  ‹ ", Style::default().fg(ACCENT)),
            Span::styled(
                truncate(&p.title, 60),
                Style::default().fg(Color::White).add_modifier(Modifier::BOLD),
            ),
            Span::styled("   (Esc to go back)", Style::default().fg(DIM)),
        ])
    } else if app.view == View::Discover {
        let mut spans = vec![Span::raw("  ")];
        for (i, (label, _, _)) in TOPICS.iter().enumerate() {
            if i == app.topic_idx {
                spans.push(Span::styled(
                    format!(" {label} "),
                    Style::default().fg(Color::Black).bg(MUTED).add_modifier(Modifier::BOLD),
                ));
            } else {
                spans.push(Span::styled(format!(" {label} "), Style::default().fg(DIM)));
            }
        }
        Line::from(spans)
    } else {
        Line::from(Span::styled(
            "  ↑↓ navigate · Enter open/play · ? help",
            Style::default().fg(DIM),
        ))
    };

    let p = Paragraph::new(vec![Line::raw(""), tabs, second]).block(
        Block::default()
            .borders(Borders::BOTTOM)
            .border_style(Style::default().fg(DIM)),
    );
    f.render_widget(p, area);
}

fn draw_body(f: &mut Frame, app: &App, area: Rect) {
    let cols = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Percentage(58), Constraint::Percentage(42)])
        .split(area);

    draw_list(f, app, cols[0]);
    draw_info(f, app, cols[1]);
}

fn draw_list(f: &mut Frame, app: &App, area: Rect) {
    let (title, items, selected): (String, Vec<ListItem>, usize) = if app.detail.is_some() {
        let items = app
            .episodes
            .iter()
            .map(|e| {
                let key = e.key();
                let prog = app.store.progress_for(&key);
                let marker = match prog {
                    Some(p) if p.finished => Span::styled("✓ ", Style::default().fg(Color::Green)),
                    Some(p) if p.position > 30.0 => {
                        Span::styled("◔ ", Style::default().fg(ACCENT))
                    }
                    _ => Span::raw("  "),
                };
                let dur = if e.duration > 0 {
                    format!("  ({})", fmt_time(e.duration as f64))
                } else {
                    String::new()
                };
                let date = fmt_date(e.date_published);
                ListItem::new(Line::from(vec![
                    marker,
                    Span::styled(truncate(&e.title, 48), Style::default().fg(Color::White)),
                    Span::styled(format!("{dur}  {date}"), Style::default().fg(DIM)),
                ]))
            })
            .collect();
        (
            format!("Episodes ({})", app.episodes.len()),
            items,
            app.episode_idx,
        )
    } else {
        match app.view {
            View::Discover => {
                let items = app
                    .results
                    .iter()
                    .map(|p| podcast_item(app, p))
                    .collect();
                (format!("Discover ({})", app.results.len()), items, app.results_idx)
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
            View::Queue => {
                let items: Vec<ListItem> = app
                    .store
                    .queue
                    .iter()
                    .enumerate()
                    .map(|(i, e)| {
                        ListItem::new(Line::from(vec![
                            Span::styled(format!(" {}. ", i + 1), Style::default().fg(ACCENT)),
                            Span::styled(truncate(&e.title, 44), Style::default().fg(Color::White)),
                            Span::styled(
                                format!("  · {}", truncate(&e.feed_title, 22)),
                                Style::default().fg(DIM),
                            ),
                        ]))
                    })
                    .collect();
                (format!("Queue ({})", app.store.queue.len()), items, app.queue_idx)
            }
        }
    };

    let list = if items.is_empty() {
        let hint = empty_hint(app);
        List::new(vec![ListItem::new(Line::styled(hint, Style::default().fg(DIM)))])
    } else {
        List::new(items)
    }
    .block(
        Block::default()
            .borders(Borders::ALL)
            .border_style(Style::default().fg(DIM))
            .title(Span::styled(
                format!(" {title} "),
                Style::default().fg(ACCENT).add_modifier(Modifier::BOLD),
            )),
    )
    .highlight_style(
        Style::default()
            .bg(Color::Rgb(0x2a, 0x2a, 0x2a))
            .add_modifier(Modifier::BOLD),
    )
    .highlight_symbol("▌ ");

    let mut state = ListState::default();
    state.select(Some(selected));
    f.render_stateful_widget(list, area, &mut state);
}

fn podcast_item<'a>(app: &App, p: &'a crate::models::Podcast) -> ListItem<'a> {
    let star = if app.store.is_subscribed(p.id) {
        Span::styled("★ ", Style::default().fg(Color::Yellow))
    } else {
        Span::raw("  ")
    };
    ListItem::new(Line::from(vec![
        star,
        Span::styled(truncate(&p.title, 40), Style::default().fg(Color::White)),
        Span::styled(
            format!("  · {}", truncate(&p.author, 22)),
            Style::default().fg(DIM),
        ),
    ]))
}

fn draw_info(f: &mut Frame, app: &App, area: Rect) {
    let mut lines: Vec<Line> = Vec::new();

    if app.detail.is_some() {
        if let Some(e) = app.episodes.get(app.episode_idx) {
            lines.push(Line::styled(
                e.title.clone(),
                Style::default().fg(Color::White).add_modifier(Modifier::BOLD),
            ));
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
            lines.push(Line::styled(meta.join("   "), Style::default().fg(ACCENT)));
            lines.push(Line::raw(""));
            for l in wrap_text(&e.description, 200) {
                lines.push(Line::styled(l, Style::default().fg(MUTED)));
            }
        }
    } else if let Some(p) = selected_podcast(app) {
        lines.push(Line::styled(
            p.title.clone(),
            Style::default().fg(Color::White).add_modifier(Modifier::BOLD),
        ));
        if !p.author.is_empty() {
            lines.push(Line::styled(p.author.clone(), Style::default().fg(ACCENT)));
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
            lines.push(Line::styled(meta.join("   ·   "), Style::default().fg(DIM)));
        }
        if !p.categories.is_empty() {
            lines.push(Line::styled(p.categories.clone(), Style::default().fg(DIM)));
        }
        lines.push(Line::raw(""));
        for l in wrap_text(&p.description, 200) {
            lines.push(Line::styled(l, Style::default().fg(MUTED)));
        }
    } else {
        lines.push(Line::styled(
            "Select an item to see details.",
            Style::default().fg(DIM),
        ));
    }

    let p = Paragraph::new(lines)
        .wrap(Wrap { trim: true })
        .block(
            Block::default()
                .borders(Borders::ALL)
                .border_style(Style::default().fg(DIM))
                .title(Span::styled(" Details ", Style::default().fg(MUTED))),
        );
    f.render_widget(p, area);
}

fn draw_player(f: &mut Frame, app: &App, area: Rect) {
    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::default().fg(ACCENT))
        .title(Span::styled(
            " Now Playing ",
            Style::default().fg(ACCENT).add_modifier(Modifier::BOLD),
        ));
    let inner = block.inner(area);
    f.render_widget(block, area);

    let Some(np) = &app.np else {
        let p = Paragraph::new(Line::styled(
            "Nothing playing — select an episode and press Enter (or r to resume).",
            Style::default().fg(DIM),
        ));
        f.render_widget(p, inner);
        return;
    };

    let rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(1), // title
            Constraint::Length(1), // gauge
            Constraint::Length(1), // controls
        ])
        .split(inner);

    let state_icon = if np.paused { "⏸" } else { "▶" };
    let title = Line::from(vec![
        Span::styled(format!("{state_icon}  "), Style::default().fg(ACCENT).add_modifier(Modifier::BOLD)),
        Span::styled(
            truncate(&np.episode.title, 56),
            Style::default().fg(Color::White).add_modifier(Modifier::BOLD),
        ),
        Span::styled(
            format!("   {}", truncate(&np.episode.feed_title, 28)),
            Style::default().fg(DIM),
        ),
    ]);
    f.render_widget(Paragraph::new(title), rows[0]);

    let ratio = if np.duration > 0.0 {
        (np.position / np.duration).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let gauge = Gauge::default()
        .gauge_style(Style::default().fg(ACCENT).bg(Color::Rgb(0x30, 0x30, 0x30)))
        .ratio(ratio)
        .label(Span::styled(
            format!("{} / {}", fmt_time(np.position), fmt_time(np.duration)),
            Style::default().fg(Color::White).add_modifier(Modifier::BOLD),
        ));
    f.render_widget(gauge, rows[1]);

    let mut controls = Vec::new();
    if let Some((i, ch)) = np.current_chapter() {
        controls.push(Span::styled(
            format!("▸ Ch {}/{}: {}", i + 1, np.chapters.len(), truncate(&ch.title, 30)),
            Style::default().fg(ACCENT),
        ));
        controls.push(Span::raw("   "));
    }
    controls.push(Span::styled(format!("{:.1}×", np.speed), Style::default().fg(MUTED)));
    if np.muted {
        controls.push(Span::styled("  🔇", Style::default().fg(Color::Red)));
    }
    controls.push(Span::styled(
        "   Space ⏯  ←/→ seek  [ ] chapter  n/p queue  -/= speed",
        Style::default().fg(DIM),
    ));
    f.render_widget(Paragraph::new(Line::from(controls)), rows[2]);
}

fn draw_status(f: &mut Frame, app: &App, area: Rect) {
    let spinner = if app.loading { "⣾ " } else { "" };
    let p = Paragraph::new(Line::from(vec![
        Span::styled(format!(" {spinner}"), Style::default().fg(ACCENT)),
        Span::styled(app.status.clone(), Style::default().fg(MUTED)),
    ]));
    f.render_widget(p, area);
}

fn draw_help(f: &mut Frame, area: Rect) {
    let w = 60u16.min(area.width.saturating_sub(4));
    let h = 22u16.min(area.height.saturating_sub(2));
    let rect = Rect {
        x: area.x + (area.width.saturating_sub(w)) / 2,
        y: area.y + (area.height.saturating_sub(h)) / 2,
        width: w,
        height: h,
    };
    f.render_widget(Clear, rect);

    let kv = |k: &str, v: &str| {
        Line::from(vec![
            Span::styled(format!("  {k:<10}"), Style::default().fg(ACCENT).add_modifier(Modifier::BOLD)),
            Span::styled(v.to_string(), Style::default().fg(MUTED)),
        ])
    };
    let lines = vec![
        Line::raw(""),
        kv("1 2 3", "Discover · Library · Queue"),
        kv("Tab", "cycle Discover topics"),
        kv("/", "search podcasts"),
        kv("↑ ↓ j k", "move selection"),
        kv("Enter", "open podcast / play episode"),
        kv("Esc", "back from podcast"),
        kv("s", "save / unsubscribe podcast"),
        kv("a", "add episode to queue"),
        kv("d", "download episode for offline"),
        kv("x", "mark played / remove from queue"),
        kv("r", "resume last played"),
        Line::raw(""),
        kv("Space", "play / pause"),
        kv("← →", "seek −15s / +30s"),
        kv("[ ]", "previous / next chapter"),
        kv("n p", "next / previous in queue"),
        kv("- =", "speed down / up    m  mute"),
        Line::raw(""),
        kv("q", "quit"),
    ];
    let p = Paragraph::new(lines).block(
        Block::default()
            .borders(Borders::ALL)
            .border_style(Style::default().fg(ACCENT))
            .title(Span::styled(
                " Keyboard ",
                Style::default().fg(ACCENT).add_modifier(Modifier::BOLD),
            )),
    );
    f.render_widget(p, rect);
}

// ---- helpers -----------------------------------------------------------

fn selected_podcast(app: &App) -> Option<crate::models::Podcast> {
    if let Some(p) = &app.detail {
        return Some(p.clone());
    }
    match app.view {
        View::Discover => app.results.get(app.results_idx).cloned(),
        View::Library => app.store.subscriptions.get(app.library_idx).cloned(),
        View::Queue => None,
    }
}

fn empty_hint(app: &App) -> String {
    if app.detail.is_some() {
        return "No episodes loaded.".into();
    }
    match app.view {
        View::Discover => {
            if app.api.is_none() {
                "Set a Podcast Index API key (see README) and restart to search.".into()
            } else {
                "Press / to search or Tab to browse topics.".into()
            }
        }
        View::Library => "No saved podcasts yet. Find one in Discover and press s.".into(),
        View::Queue => "Queue is empty. Open an episode and press a to add it.".into(),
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

/// Crude word-wrap to a max character budget across a few lines.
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
