use crate::models::Chapter;
use anyhow::{anyhow, Result};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::process::Stdio;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixStream;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender};

/// Commands the app sends to the player task.
#[derive(Debug, Clone)]
pub enum PlayerCmd {
    /// Load a URL (or local file path). `start` seeks after load; `paused`
    /// leaves it paused (used when restoring a previous session).
    Load { url: String, start: f64, paused: bool },
    TogglePause,
    SeekRelative(f64),
    SeekAbsolute(f64),
    SetSpeed(f64),
    SetVolume(f64),
    /// Set the mpv audio-filter chain (empty string clears it).
    SetAf(String),
    ToggleMute,
    NextChapter,
    PrevChapter,
    Quit,
}

/// Updates the player task pushes back to the app.
#[derive(Debug, Clone)]
pub enum PlayerEvent {
    Position(f64),
    Duration(f64),
    Paused(bool),
    Speed(f64),
    Chapters(Vec<Chapter>),
    Ended,
    Loaded,
    Error(String),
}

const SOCK_NAME: &str = "curlypod-mpv.sock";

fn socket_path() -> PathBuf {
    std::env::temp_dir().join(SOCK_NAME)
}

/// Spawn mpv (headless) and a task that bridges commands <-> events over its
/// JSON IPC socket. Returns the command sender; events arrive on `evt_tx`.
pub async fn spawn(evt_tx: UnboundedSender<PlayerEvent>) -> Result<UnboundedSender<PlayerCmd>> {
    let sock = socket_path();
    let _ = std::fs::remove_file(&sock);

    let mut child = tokio::process::Command::new("mpv")
        .arg("--idle=yes")
        .arg("--no-video")
        .arg("--no-terminal")
        .arg("--force-seekable=yes")
        .arg("--cache=yes")
        .arg("--volume-max=200")
        .arg("--really-quiet")
        .arg(format!("--input-ipc-server={}", sock.display()))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| anyhow!("failed to start mpv (is it installed?): {e}"))?;

    // Wait for the IPC socket to appear, then connect.
    let mut stream = None;
    for _ in 0..50 {
        if sock.exists() {
            if let Ok(s) = UnixStream::connect(&sock).await {
                stream = Some(s);
                break;
            }
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    let stream = stream.ok_or_else(|| anyhow!("could not connect to mpv IPC socket"))?;

    let (cmd_tx, cmd_rx) = tokio::sync::mpsc::unbounded_channel::<PlayerCmd>();

    tokio::spawn(async move {
        if let Err(e) = run(stream, cmd_rx, evt_tx.clone()).await {
            let _ = evt_tx.send(PlayerEvent::Error(e.to_string()));
        }
        let _ = child.kill().await;
    });

    Ok(cmd_tx)
}

const REQ_CHAPTERS: i64 = 100;

async fn run(
    stream: UnixStream,
    mut cmd_rx: UnboundedReceiver<PlayerCmd>,
    evt_tx: UnboundedSender<PlayerEvent>,
) -> Result<()> {
    let (read_half, mut write_half) = stream.into_split();
    let mut reader = BufReader::new(read_half).lines();

    // Observe the properties we care about; mpv will push changes to us.
    for (id, prop) in [
        (1, "time-pos"),
        (2, "duration"),
        (3, "pause"),
        (4, "speed"),
    ] {
        let c = json!({"command": ["observe_property", id, prop]});
        write_line(&mut write_half, &c).await?;
    }

    // State needed to apply a deferred seek/pause once a file finishes loading.
    let mut pending_start = 0.0f64;
    let mut pending_paused = false;

    loop {
        tokio::select! {
            cmd = cmd_rx.recv() => {
                let Some(cmd) = cmd else { break };
                match cmd {
                    PlayerCmd::Load { url, start, paused } => {
                        pending_start = start;
                        pending_paused = paused;
                        write_line(&mut write_half, &json!({"command": ["loadfile", url, "replace"]})).await?;
                    }
                    PlayerCmd::TogglePause => {
                        write_line(&mut write_half, &json!({"command": ["cycle", "pause"]})).await?;
                    }
                    PlayerCmd::SeekRelative(s) => {
                        write_line(&mut write_half, &json!({"command": ["seek", s, "relative"]})).await?;
                    }
                    PlayerCmd::SeekAbsolute(s) => {
                        write_line(&mut write_half, &json!({"command": ["seek", s, "absolute"]})).await?;
                    }
                    PlayerCmd::SetSpeed(sp) => {
                        write_line(&mut write_half, &json!({"command": ["set_property", "speed", sp]})).await?;
                    }
                    PlayerCmd::SetVolume(v) => {
                        write_line(&mut write_half, &json!({"command": ["set_property", "volume", v]})).await?;
                    }
                    PlayerCmd::SetAf(af) => {
                        write_line(&mut write_half, &json!({"command": ["set_property", "af", af]})).await?;
                    }
                    PlayerCmd::ToggleMute => {
                        write_line(&mut write_half, &json!({"command": ["cycle", "mute"]})).await?;
                    }
                    PlayerCmd::NextChapter => {
                        write_line(&mut write_half, &json!({"command": ["add", "chapter", 1]})).await?;
                    }
                    PlayerCmd::PrevChapter => {
                        write_line(&mut write_half, &json!({"command": ["add", "chapter", -1]})).await?;
                    }
                    PlayerCmd::Quit => {
                        let _ = write_line(&mut write_half, &json!({"command": ["quit"]})).await;
                        break;
                    }
                }
            }
            line = reader.next_line() => {
                let Some(line) = line? else { break };
                if line.trim().is_empty() { continue; }
                let Ok(v) = serde_json::from_str::<Value>(&line) else { continue };

                // Replies to our explicit get_property requests.
                if v.get("request_id").and_then(|r| r.as_i64()) == Some(REQ_CHAPTERS) {
                    let chapters = parse_chapter_list(v.get("data"));
                    let _ = evt_tx.send(PlayerEvent::Chapters(chapters));
                    continue;
                }

                match v.get("event").and_then(|e| e.as_str()) {
                    Some("file-loaded") => {
                        if pending_start > 1.0 {
                            let _ = write_line(&mut write_half,
                                &json!({"command": ["seek", pending_start, "absolute"]})).await;
                        }
                        let pause_val = pending_paused;
                        let _ = write_line(&mut write_half,
                            &json!({"command": ["set_property", "pause", pause_val]})).await;
                        // Ask for the chapter list now that the file is open.
                        let _ = write_line(&mut write_half,
                            &json!({"command": ["get_property", "chapter-list"], "request_id": REQ_CHAPTERS})).await;
                        let _ = evt_tx.send(PlayerEvent::Loaded);
                    }
                    Some("end-file") => {
                        // Only treat a natural end-of-file as "ended" (skip aborts).
                        let reason = v.get("reason").and_then(|r| r.as_str()).unwrap_or("");
                        if reason == "eof" {
                            let _ = evt_tx.send(PlayerEvent::Ended);
                        }
                    }
                    Some("property-change") => {
                        let name = v.get("name").and_then(|n| n.as_str()).unwrap_or("");
                        let data = v.get("data");
                        match name {
                            "time-pos" => {
                                if let Some(p) = data.and_then(|d| d.as_f64()) {
                                    let _ = evt_tx.send(PlayerEvent::Position(p));
                                }
                            }
                            "duration" => {
                                if let Some(d) = data.and_then(|d| d.as_f64()) {
                                    let _ = evt_tx.send(PlayerEvent::Duration(d));
                                }
                            }
                            "pause" => {
                                if let Some(b) = data.and_then(|d| d.as_bool()) {
                                    let _ = evt_tx.send(PlayerEvent::Paused(b));
                                }
                            }
                            "speed" => {
                                if let Some(sp) = data.and_then(|d| d.as_f64()) {
                                    let _ = evt_tx.send(PlayerEvent::Speed(sp));
                                }
                            }
                            _ => {}
                        }
                    }
                    _ => {}
                }
            }
        }
    }
    Ok(())
}

async fn write_line(
    w: &mut (impl AsyncWriteExt + Unpin),
    v: &Value,
) -> Result<()> {
    let mut line = serde_json::to_string(v)?;
    line.push('\n');
    w.write_all(line.as_bytes()).await?;
    w.flush().await?;
    Ok(())
}

fn parse_chapter_list(data: Option<&Value>) -> Vec<Chapter> {
    let mut out = Vec::new();
    if let Some(arr) = data.and_then(|d| d.as_array()) {
        for (idx, c) in arr.iter().enumerate() {
            let start = c.get("time").and_then(|t| t.as_f64()).unwrap_or(0.0);
            let title = c
                .get("title")
                .and_then(|t| t.as_str())
                .filter(|s| !s.is_empty())
                .map(|s| s.to_string())
                .unwrap_or_else(|| format!("Chapter {}", idx + 1));
            out.push(Chapter { start, title });
        }
    }
    out
}
