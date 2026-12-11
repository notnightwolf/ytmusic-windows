//! Discord Rich Presence: shows "Listening to YouTube Music" in Discord with title,
//! artist, cover art and progress.
//!
//! Talks to Discord's local IPC interface directly (Windows: named pipe
//! `\\.\pipe\discord-ipc-N`, otherwise a Unix socket). A background thread holds the
//! connection, reconnects when needed and only ever sends the latest state, at most
//! every few seconds (Discord rate-limits SET_ACTIVITY anyway).

use crate::media::PlayerState;
use serde_json::{json, Value};
use std::io::{self, Read, Write};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// Minimum spacing between two updates (Discord: 5 per 20 s).
const MIN_INTERVAL: Duration = Duration::from_secs(4);
/// Wait between connection attempts while Discord is not running.
const RETRY_INTERVAL: Duration = Duration::from_secs(15);
/// How long the presence stays up while paused (with a pause icon) before it is cleared.
const PAUSE_CLEAR: Duration = Duration::from_secs(10 * 60);

/// Image keys under "Rich Presence → Art Assets" in the Discord Developer Portal
/// (sources: assets/discord/play.png and pause.png).
const ASSET_PLAY: &str = "play";
const ASSET_PAUSE: &str = "pause";
/// Line under the name in the member list: 0 = app name, 1 = state (artist), 2 = details.
const STATUS_DISPLAY_STATE: u8 = 1;

const OP_HANDSHAKE: u32 = 0;
const OP_FRAME: u32 = 1;
const OP_CLOSE: u32 = 2;
const OP_PING: u32 = 3;
const OP_PONG: u32 = 4;

/// New state for the background thread.
struct Update {
    activity: Option<Value>,
    paused: bool,
}

pub struct Discord {
    tx: Sender<Update>,
}

impl Discord {
    pub fn new(client_id: String) -> Self {
        let (tx, rx) = mpsc::channel();
        let _ = std::thread::Builder::new()
            .name("discord-rpc".into())
            .spawn(move || worker(&client_id, rx));
        Self { tx }
    }

    /// Shows the current player state. Without a track the presence is cleared; while
    /// paused it stays up with a pause icon (for at most `PAUSE_CLEAR`).
    pub fn update(&self, s: &PlayerState) {
        let _ = self.tx.send(Update {
            activity: activity(s, unix_ms()),
            paused: !s.playing,
        });
    }
}

fn unix_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

/// Text for Discord: 2..=128 characters, otherwise Discord rejects the whole activity.
fn field(s: &str) -> Option<String> {
    let s = s.trim();
    if s.is_empty() {
        return None;
    }
    let mut out: String = s.chars().take(128).collect();
    if out.chars().count() < 2 {
        out.push(' '); // e.g. a track titled "X"
    }
    Some(out)
}

/// Builds the activity for SET_ACTIVITY (`None` = clear the presence).
fn activity(s: &PlayerState, now_ms: i64) -> Option<Value> {
    if !s.has_track() {
        return None;
    }
    // 2 = "Listening to"; the member list shows the artist instead of "YouTube Music".
    let mut a = json!({ "type": 2, "status_display_type": STATUS_DISPLAY_STATE });
    a["details"] = json!(field(&s.title)?);
    if let Some(artist) = field(&s.artist) {
        a["state"] = json!(artist);
    }
    // Progress bar only while playing: Discord always lets it run with the clock and
    // cannot hold it at a position, so a paused track gets no bar.
    if s.playing && s.duration.is_finite() && s.duration > 0.0 {
        let start = now_ms - (s.position.max(0.0) * 1000.0) as i64;
        a["timestamps"] = json!({ "start": start, "end": start + (s.duration * 1000.0) as i64 });
    }
    let mut assets = serde_json::Map::new();
    // Discord accepts external image URLs directly, but only https and at most 256 characters.
    if s.artwork.starts_with("https://") && s.artwork.len() <= 256 {
        assets.insert("large_image".into(), json!(s.artwork));
        if let Some(album) = field(&s.album) {
            assets.insert("large_text".into(), json!(album));
        }
    }
    // Small icon at the bottom right of the cover.
    let (icon, text) = if s.playing {
        (ASSET_PLAY, "Playing")
    } else {
        (ASSET_PAUSE, "Paused")
    };
    assets.insert("small_image".into(), json!(icon));
    assets.insert("small_text".into(), json!(text));
    a["assets"] = Value::Object(assets);
    if valid_video_id(&s.video_id) {
        a["buttons"] = json!([{
            "label": "Listen on YouTube Music",
            "url": format!("https://music.youtube.com/watch?v={}", s.video_id),
        }]);
    }
    Some(a)
}

fn valid_video_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 32 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

// ---------- Background thread ----------

fn worker(client_id: &str, rx: Receiver<Update>) {
    let mut conn: Option<Conn> = None;
    let mut want: Option<Value> = None;
    let mut dirty = false;
    let mut last_send: Option<Instant> = None;
    let mut last_attempt: Option<Instant> = None;
    let mut reported_failure = false;
    // Pause: until when the presence stays up; after that it stays cleared until playback resumes.
    let mut pause_deadline: Option<Instant> = None;
    let mut pause_expired = false;

    loop {
        // Wait until the next allowed action, collecting new states (only the latest counts).
        let wait = if !dirty {
            None
        } else if conn.is_some() {
            Some(remaining(last_send, MIN_INTERVAL))
        } else {
            Some(remaining(last_attempt, RETRY_INTERVAL))
        };
        let until_deadline = pause_deadline.map(|d| d.saturating_duration_since(Instant::now()));
        let wait = match (wait, until_deadline) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
        let msg = match wait {
            None => rx.recv().map_err(|_| RecvTimeoutError::Disconnected),
            Some(d) if d.is_zero() => rx.try_recv().map_err(|e| match e {
                mpsc::TryRecvError::Empty => RecvTimeoutError::Timeout,
                mpsc::TryRecvError::Disconnected => RecvTimeoutError::Disconnected,
            }),
            Some(d) => rx.recv_timeout(d),
        };
        match msg {
            Ok(u) => {
                let v = if u.paused {
                    if pause_deadline.is_none() && !pause_expired {
                        pause_deadline = Some(Instant::now() + PAUSE_CLEAR);
                    }
                    if pause_expired {
                        None
                    } else {
                        u.activity
                    }
                } else {
                    pause_deadline = None;
                    pause_expired = false;
                    u.activity
                };
                dirty |= v != want;
                want = v;
                continue; // collect further messages, then send
            }
            Err(RecvTimeoutError::Disconnected) => return, // app quit or feature turned off
            Err(RecvTimeoutError::Timeout) => {}
        }
        if pause_deadline.is_some_and(|d| Instant::now() >= d) {
            pause_deadline = None;
            pause_expired = true;
            dirty |= want.is_some();
            want = None;
        }
        if !dirty {
            continue;
        }
        if conn.is_none() {
            if want.is_none() {
                dirty = false; // nothing to show, so no need to connect
                continue;
            }
            last_attempt = Some(Instant::now());
            match Conn::open(client_id) {
                Ok(c) => {
                    if cfg!(debug_assertions) {
                        eprintln!("[discord] connected");
                    }
                    reported_failure = false;
                    conn = Some(c);
                }
                Err(e) => {
                    if !reported_failure {
                        eprintln!("[discord] Not connected: {e}");
                        reported_failure = true;
                    }
                    continue;
                }
            }
        }
        let Some(c) = conn.as_mut() else { continue };
        match c.set_activity(want.as_ref()) {
            Ok(()) => {
                dirty = false;
                last_send = Some(Instant::now());
            }
            Err(e) => {
                eprintln!("[discord] Connection lost: {e}");
                conn = None;
            }
        }
    }
}

fn remaining(since: Option<Instant>, interval: Duration) -> Duration {
    since.map_or(Duration::ZERO, |t| interval.saturating_sub(t.elapsed()))
}

// ---------- IPC connection ----------

#[cfg(target_os = "windows")]
type Stream = std::fs::File;
#[cfg(unix)]
type Stream = std::os::unix::net::UnixStream;

struct Conn {
    stream: Stream,
    nonce: u64,
}

impl Conn {
    fn open(client_id: &str) -> io::Result<Self> {
        let mut last_err = io::Error::new(io::ErrorKind::NotFound, "Discord is not running");
        for path in socket_paths() {
            match open_stream(&path) {
                Ok(stream) => {
                    let mut c = Conn { stream, nonce: 0 };
                    match c.handshake(client_id) {
                        Ok(()) => return Ok(c),
                        Err(e) => last_err = e,
                    }
                }
                Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                Err(e) => last_err = e,
            }
        }
        Err(last_err)
    }

    fn handshake(&mut self, client_id: &str) -> io::Result<()> {
        write_frame(
            &mut self.stream,
            OP_HANDSHAKE,
            &json!({ "v": 1, "client_id": client_id }),
        )?;
        let (op, body) = self.read()?;
        if op == OP_FRAME && body["evt"] == "READY" {
            Ok(())
        } else {
            Err(io::Error::other(format!("handshake rejected: {body}")))
        }
    }

    fn set_activity(&mut self, activity: Option<&Value>) -> io::Result<()> {
        self.nonce += 1;
        let nonce = self.nonce.to_string();
        let cmd = json!({
            "cmd": "SET_ACTIVITY",
            "args": { "pid": std::process::id(), "activity": activity },
            "nonce": nonce,
        });
        write_frame(&mut self.stream, OP_FRAME, &cmd)?;
        // Read the reply, otherwise the buffer fills up. Errors from Discord (e.g. an
        // invalid field) are only logged: the connection stays usable.
        loop {
            let (op, body) = self.read()?;
            if op == OP_FRAME && body["nonce"] == nonce.as_str() {
                if body["evt"] == "ERROR" {
                    eprintln!("[discord] SET_ACTIVITY rejected: {}", body["data"]);
                } else if cfg!(debug_assertions) {
                    eprintln!("[discord] Activity set: {}", body["data"]);
                }
                return Ok(());
            }
        }
    }

    /// Reads the next frame; answers PINGs, CLOSE becomes an error.
    fn read(&mut self) -> io::Result<(u32, Value)> {
        loop {
            let (op, body) = read_frame(&mut self.stream)?;
            match op {
                OP_PING => write_frame(&mut self.stream, OP_PONG, &body)?,
                OP_CLOSE => return Err(io::Error::other(format!("Discord closed the connection: {body}"))),
                _ => return Ok((op, body)),
            }
        }
    }
}

fn write_frame(w: &mut impl Write, op: u32, body: &Value) -> io::Result<()> {
    let payload = serde_json::to_vec(body)?;
    let mut buf = Vec::with_capacity(8 + payload.len());
    buf.extend_from_slice(&op.to_le_bytes());
    buf.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    buf.extend_from_slice(&payload);
    w.write_all(&buf)?;
    w.flush()
}

fn read_frame(r: &mut impl Read) -> io::Result<(u32, Value)> {
    let mut header = [0u8; 8];
    r.read_exact(&mut header)?;
    let op = u32::from_le_bytes(header[..4].try_into().unwrap());
    let len = u32::from_le_bytes(header[4..].try_into().unwrap()) as usize;
    if len > 1 << 20 {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "frame too large"));
    }
    let mut payload = vec![0u8; len];
    r.read_exact(&mut payload)?;
    let body = serde_json::from_slice(&payload).unwrap_or(Value::Null);
    Ok((op, body))
}

#[cfg(target_os = "windows")]
fn socket_paths() -> Vec<std::path::PathBuf> {
    (0..10).map(|i| format!(r"\\.\pipe\discord-ipc-{i}").into()).collect()
}

#[cfg(unix)]
fn socket_paths() -> Vec<std::path::PathBuf> {
    let mut bases: Vec<std::path::PathBuf> = ["XDG_RUNTIME_DIR", "TMPDIR", "TMP", "TEMP"]
        .iter()
        .filter_map(|v| std::env::var_os(v).map(Into::into))
        .collect();
    bases.push("/tmp".into());
    let mut out = Vec::new();
    for base in bases {
        // Also Flatpak and Snap installations of Discord.
        for sub in ["", "app/com.discordapp.Discord", "snap.discord"] {
            for i in 0..10 {
                out.push(base.join(sub).join(format!("discord-ipc-{i}")));
            }
        }
    }
    out
}

#[cfg(target_os = "windows")]
fn open_stream(path: &std::path::Path) -> io::Result<Stream> {
    std::fs::OpenOptions::new().read(true).write(true).open(path)
}

#[cfg(unix)]
fn open_stream(path: &std::path::Path) -> io::Result<Stream> {
    Stream::connect(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn playing() -> PlayerState {
        PlayerState {
            title: "New Rules".into(),
            artist: "Dua Lipa".into(),
            album: "Dua Lipa (Deluxe)".into(),
            artwork: "https://lh3.googleusercontent.com/abc=w544-h544".into(),
            playing: true,
            position: 30.0,
            duration: 225.0,
            video_id: "k2qgadSvNyU".into(),
        }
    }

    #[test]
    fn builds_listening_activity() {
        let a = activity(&playing(), 1_000_000).unwrap();
        assert_eq!(a["type"], 2);
        assert_eq!(a["details"], "New Rules");
        assert_eq!(a["state"], "Dua Lipa");
        assert_eq!(a["timestamps"]["start"], 970_000);
        assert_eq!(a["timestamps"]["end"], 1_195_000);
        assert_eq!(a["assets"]["large_text"], "Dua Lipa (Deluxe)");
        assert_eq!(a["buttons"][0]["url"], "https://music.youtube.com/watch?v=k2qgadSvNyU");
    }

    #[test]
    fn paused_keeps_track_without_timer() {
        let a = activity(
            &PlayerState {
                playing: false,
                ..playing()
            },
            0,
        )
        .unwrap();
        assert_eq!(a["assets"]["small_image"], "pause");
        assert_eq!(a["assets"]["small_text"], "Paused");
        assert!(a.get("timestamps").is_none());
        assert_eq!(activity(&playing(), 0).unwrap()["assets"]["small_image"], "play");
        assert_eq!(a["status_display_type"], 1);
        assert!(activity(
            &PlayerState {
                title: String::new(),
                ..playing()
            },
            0
        )
        .is_none());
    }

    #[test]
    fn respects_discord_limits() {
        let s = PlayerState {
            title: "X".into(),
            artist: String::new(),
            artwork: format!("https://example.com/{}", "a".repeat(300)),
            video_id: "bad id\"".into(),
            duration: f64::INFINITY,
            ..playing()
        };
        let a = activity(&s, 0).unwrap();
        assert_eq!(a["details"].as_str().unwrap().chars().count(), 2);
        assert!(a.get("state").is_none() && a["assets"].get("large_image").is_none() && a.get("buttons").is_none());
        assert!(a.get("timestamps").is_none());
        assert_eq!(field(&"ä".repeat(200)).unwrap().chars().count(), 128);
    }

    #[test]
    fn frame_roundtrip() {
        let mut buf = Vec::new();
        write_frame(&mut buf, OP_FRAME, &json!({ "a": 1 })).unwrap();
        assert_eq!(&buf[..4], &1u32.to_le_bytes());
        let (op, body) = read_frame(&mut buf.as_slice()).unwrap();
        assert_eq!((op, body), (OP_FRAME, json!({ "a": 1 })));
    }
}
