# curlypod

A fast, keyboard-driven **terminal podcast player** — discover shows, build a library, queue
and download episodes, and listen with resume, chapters, bookmarks, and a sleep timer, all
without leaving the terminal.

Built with **Rust** + [ratatui](https://ratatui.rs), with playback driven by **mpv** over its
JSON IPC socket. Single static binary, no runtime.

---

## Highlights

- **Discover → subscribe → listen, end to end.** Browse 11 curated topics or free-text search
  the [Podcast Index](https://podcastindex.org), subscribe to a library, and play instantly.
- **Rock-solid playback via mpv.** Play/pause, seek, variable speed (remembered *per show*),
  volume boost, mute, skip-silence, and chapter navigation — all over mpv's IPC socket, so the
  audio engine is battle-tested and the TUI stays responsive.
- **Never lose your place.** Per-episode resume, a one-key "resume last", played/unplayed
  tracking, bookmarks you can jump back to, and a recently-played history.
- **A "New Episodes" inbox.** Aggregates the latest across everything you subscribe to, with an
  unread badge and optional **auto-download** for favorite shows.
- **Offline & organized.** Download for offline play, build playlists, queue with auto-advance,
  reorder on the fly, and filter by All / Unplayed / Downloaded.
- **Cover art in the terminal.** Kitty / Sixel / iTerm2 graphics where supported, with a tasteful
  Unicode half-block fallback everywhere else.
- **OPML in and out.** Import your subscriptions from any podcast app, export them anytime.
- **Listening stats.** A "Year in Review" with total time, episodes finished, current streak, and
  your top shows.
- **5 themes, JSON state.** Coral / Nord / Gruvbox / Solarized / Mono; everything persists as plain
  JSON you can read and back up.
- **Optional memory integration.** One key sends a listening note to a local
  [curlyos-core](https://github.com/hitensaxena) instance — off by default, fully optional.

---

## Install

Requires a Rust toolchain ([rustup](https://rustup.rs)) and **[mpv](https://mpv.io)** on your `PATH`.

```bash
git clone https://github.com/hitensaxena/curlypod
cd curlypod
cargo install --path .     # installs `curlypod` into ~/.cargo/bin
```

Or just build it:

```bash
cargo build --release      # ./target/release/curlypod
```

## Setup

Discovery uses the free **Podcast Index** API. Grab a key + secret at
[api.podcastindex.org/signup](https://api.podcastindex.org/signup), then provide them either way:

```bash
# Environment (overrides the config file)
export CURLYPOD_PI_KEY=your_key
export CURLYPOD_PI_SECRET=your_secret
```

…or press **`A`** in-app to enter them once — they're saved to
`~/.config/curlypod/config.json`. (Your Library, Queue, and Downloads work without a key; only
search/discovery needs one.)

## Usage

```bash
curlypod                   # launch the player
```

It talks to **mpv** over a Unix socket it spawns automatically. No other configuration needed.

---

## Views

Switch with number keys `1`–`6`.

| # | View | What it is |
|---|------|-----------|
| 1 | **New** | New-Episodes inbox — newest-first across all subscriptions, unread `●` markers, badge count, optional auto-download |
| 2 | **Discover** | 11 curated topics (Trending, AI, Design, Psychology, Philosophy, Spirituality, Technology, Science, Health, Business, History) + free-text search |
| 3 | **Library** | Your subscribed shows; OPML import/export lives here |
| 4 | **Playlists** | Named collections you build and reorder |
| 5 | **Queue** | Up-next line with auto-advance; reorderable |
| 6 | **Downloads** | Offline episodes |

A persistent **player bar** shows now-playing, a progress bar, speed, volume, and any active
sleep timer; the right pane shows episode details and cover art.

---

## Keys

```
1-6              switch view                 Enter   open show / play episode
j/k  ↑ ↓         move selection              Esc     back out of a show
/                search (Discover)           ?       help          q  quit
Tab / Shift-Tab  cycle Discover topics

Playback   Space play/pause · ←/→ (h/l) seek ∓15s · n/p next/prev · -/= speed
           m mute · v volume 100→125→150→200% · z skip-silence · g chapters · [ ] chapter ∓
Library    s subscribe · D toggle auto-download · i/e OPML import/export
Episodes   a queue · P add to playlist · d download · x played/unplayed · f filter (All/Unplayed/Downloaded)
Queue/PL   J/K reorder · x remove
Save spots r resume last · b bookmark here · B browse bookmarks · H history
More       t sleep timer · Y year-in-review · T cycle theme · C settings · o → curlyos memory
```

Press `?` in-app for the full keymap.

---

## Configuration & data

Everything is plain JSON, in platform-standard locations (overridable with
`CURLYPOD_CONFIG_DIR` / `CURLYPOD_DATA_DIR`):

- **Config** — `~/.config/curlypod/config.json` (Podcast Index key/secret, theme, default volume,
  skip-silence, optional `curlyos_url`).
- **Data** — `~/.local/share/curlypod/` (subscriptions, queue, playlists, progress, downloads,
  bookmarks, per-show speeds, history, stats, inbox state) plus a `downloads/` folder for the
  audio files. On macOS these live under `~/Library/Application Support/curlypod/`.

No telemetry. No account. Your subscriptions and listening data never leave your machine
(unless you opt into the curlyos memory note).

---

## Architecture

```
src/
  main.rs     entry point; spawns mpv + the event loop; self-tests
  app.rs      all state, views, key/mouse handling, queue/playlist/bookmark logic
  ui.rs       pure rendering — tabs, list/detail, player bar, modals, artwork
  player.rs   mpv bridge — spawns mpv headless, talks JSON IPC over a Unix socket
  api.rs      Podcast Index client (SHA-1 auth, search + episodes)
  store.rs    JSON persistence + OPML import/export
  config.rs   config file + env-var resolution
  models.rs   Podcast / Episode / Chapter / Playlist types
  theme.rs    color themes
  curlyos.rs  optional listening-note ingest into curlyos-core
```

- **mpv owns the audio.** curlypod spawns `mpv --idle --no-video --input-ipc-server=…` and drives
  it with JSON commands (load, seek, speed, chapter, audio filters) while consuming position /
  duration / chapter / ended events — so playback is reliable and the UI never blocks on it.
- **State is JSON.** Every list, position, and stat is a small JSON file you can inspect, edit, or
  back up. OPML import/export keeps you portable.

## Requirements

- **Rust** (stable) to build.
- **mpv** on `PATH` for playback.
- A free **Podcast Index** API key + secret for discovery (Library/Queue/Downloads work without).

## License

Personal project — all rights reserved unless a license file says otherwise.
