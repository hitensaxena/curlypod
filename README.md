# curlypod 🎧

A fast terminal podcast player. Discover shows by topic (AI, Design, Psychology,
Philosophy, Spirituality, …), save the ones you like, and listen right inside the
terminal — with play/pause, seek, chapters, variable speed, a play queue, offline
downloads, and **resume-where-you-left-off** for every episode.

Built with Rust + [ratatui](https://ratatui.rs). Audio is driven by
[`mpv`](https://mpv.io) over its JSON IPC socket, so streaming, seeking, and
chapter navigation are rock solid.

## Features

- **New Episodes inbox** — the default landing view: the latest episodes across
  every show you follow, merged newest-first. New-since-you-last-looked episodes
  are marked `●` and the tab shows a count badge. Refreshes in the background on
  launch (throttle-aware) and on demand with `R`.
- **OPML import/export** — bring your subscriptions in from any other podcast app
  (`i`) and back them up (`e`).
- **Discover** — one-key topic browsing (Trending, AI, Design, Psychology,
  Philosophy, Spirituality, Technology, Science, Health, Business, History) plus
  free-text search across the whole Podcast Index.
- **Library** — save/subscribe to shows; they persist across sessions.
- **Playlists** — create named collections, add episodes (`P`), and play through
  them with auto-advance from one episode to the next.
- **Player** — play / pause, seek ±15/30s, previous / next **chapter**, variable
  speed (0.5–3×), mute.
- **Sleep timer** — 15/30/45/60 min or "end of episode" (`t`); remaining time
  shows in the player bar and pauses you when it runs out.
- **Chapter jump menu** — `g` opens a list of all chapters; Enter seeks there.
- **Bookmarks** — mark the current moment (`b`) and jump back to any of them
  later (`B`); persisted across sessions.
- **Per-show speed memory** — your speed for each show is remembered and
  re-applied automatically next time.
- **Volume boost** (`v`, up to 200%) and **skip-silence** (`z`, mpv filter).
- **Filters** — `f` cycles a list between All / Unplayed / Downloaded.
- **Reorder** — `J`/`K` move the selected item down/up in the Queue or a playlist.
- **History** — `H` shows recently played; Enter resumes any of them.
- **In-app setup** — `A` enters your Podcast Index key/secret (no file editing);
  search goes live immediately.
- **Mouse** — scroll wheel moves the selection.
- **Auto-download favorites** — mark a show with `D`; its new episodes download
  automatically on inbox refresh (capped at 5/refresh).
- **CurlyOS memory** — finishing an episode (or pressing `o`) pipes a listening
  note into [curlyos-core](http://localhost:8643) via `POST /api/ingest`. Set
  `curlyos_url` in config to point elsewhere, or `"off"` to disable.
- **Year in Review / stats** — `Y` opens a listening dashboard: total time,
  episodes finished, current streak, and your top shows as bars.
- **Themes** — `T` cycles color themes (Coral, Nord, Gruvbox, Solarized, Mono);
  your choice is remembered.
- **Settings screen** — `C` opens an in-app config for theme, default volume,
  skip-silence, CurlyOS, and your API key — no file editing needed.
- **Resume last playback** — every episode remembers its position; press `r` to
  jump back into the last thing you were listening to.
- **Queue** — line up episodes; auto-advances to the next when one ends.
- **Downloads manager** — download episodes for offline (`d`), browse them in the
  Downloads view, and delete to reclaim space (`x`). Downloaded episodes play
  from disk automatically.
- **Artwork** — podcast/episode cover art renders right in the details pane using
  your terminal's image protocol (Kitty graphics on Ghostty/Kitty, iTerm2, or
  Sixel — with a Unicode half-block fallback everywhere else).
- **Played/unplayed tracking** — finished episodes are marked; toggle with `x`.

## Requirements

- **mpv** — `brew install mpv` (macOS) or your distro's package manager.
- **A free Podcast Index API key** — register at
  <https://api.podcastindex.org/signup> (takes ~1 minute). You'll get a *key* and
  a *secret*.

## Setup

Provide your Podcast Index credentials either way:

**Option A — config file** (`~/.config/curlypod/config.json` on Linux,
`~/Library/Application Support/curlypod/config.json` on macOS):

```json
{
  "pi_key": "YOUR_KEY",
  "pi_secret": "YOUR_SECRET",
  "curlyos_url": "http://localhost:8643"
}
```

(`curlyos_url` is optional — it enables piping listening history into
curlyos-core memory; set it to `"off"` to disable. You can also set the keys
in-app with `A`.)

**Option B — environment variables:**

```sh
export CURLYPOD_PI_KEY=YOUR_KEY
export CURLYPOD_PI_SECRET=YOUR_SECRET
```

Without a key the app still runs — your Library, Queue, downloads, and playback
all work — but Discover/search need the key.

## Run

```sh
cargo run --release
# or install it on your PATH:
cargo install --path .
curlypod
```

## Keys

| Key | Action |
|-----|--------|
| `1`–`6` | New · Discover · Library · Playlists · Queue · Downloads |
| `Tab` | cycle Discover topics (or views elsewhere) |
| `R` | refresh New episodes |
| `i` / `e` | import / export OPML (Library view) |
| `/` | search podcasts |
| `↑ ↓` / `j k` | move selection |
| `Enter` | open podcast/playlist · play episode |
| `Esc` | back from a drill-down |
| `s` | save / unsubscribe a podcast |
| `a` | add episode to queue |
| `P` | add episode to a playlist (picker / create new) |
| `c` | create a playlist (Playlists view) |
| `d` | download episode for offline |
| `x` | delete / remove from list / mark played |
| `r` | resume last played |
| `Space` | play / pause |
| `← →` / `h l` | seek −15s / +30s |
| `[` `]` | previous / next chapter |
| `n` `p` | next / previous in the current context (queue or playlist) |
| `-` `=` | speed down / up (remembered per show) |
| `t` | sleep timer |
| `g` | jump to a chapter |
| `b` `B` | bookmark here / browse bookmarks |
| `v` `z` | volume boost / skip-silence |
| `f` | cycle filter (all / unplayed / downloaded) |
| `J` `K` | reorder selected item down / up (Queue or playlist) |
| `H` | recently played (resume) |
| `A` | enter Podcast Index key/secret in-app |
| `D` | toggle auto-download for the selected show |
| `o` | save current episode to CurlyOS memory |
| `Y` | Year-in-Review / listening stats |
| `C` | settings screen |
| `T` | cycle color theme |
| `m` | mute |
| `?` | help overlay |
| `q` | quit |

> **Tip:** `x` is context-sensitive — in Playlists it deletes the playlist, inside
> a playlist it removes the episode, in Queue it removes from the queue, in
> Downloads it deletes the file, and elsewhere it toggles played/unplayed.

## Where data lives

- Config: `~/.config/curlypod/config.json`
- State (subscriptions, queue, progress, downloads): the platform data dir, e.g.
  `~/Library/Application Support/curlypod/` on macOS or
  `~/.local/share/curlypod/` on Linux.

## Troubleshooting

- **"could not connect to mpv IPC socket"** — make sure `mpv` is installed and on
  your `PATH` (`which mpv`).
- **Search returns an auth error** — double-check your key/secret; the request is
  signed with `SHA1(key + secret + unix_time)`.
