//! Persistent settings (window size/position, behavior, user agent).

use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

/// Default user agent (`None` = the WebView's own user agent).
///
/// Windows: deliberately NO foreign user agent. While streaming (SABR/UMP,
/// "Stream Protection"), YouTube has BotGuard attest the real browser environment.
/// If the user agent does not match the engine (e.g. a Firefox UA inside the
/// Edge-based WebView2), the server rejects the stream after ~15–30 s and the
/// player shows "Something went wrong" (the qoe report says `ump.spsrejectfailure`).
/// WebView2's own UA is Edge's and always matches the installed version.
///
/// Other systems: desktop Firefox, because Google otherwise sometimes rejects
/// sign-in from WebKitGTK/WKWebView as an "insecure browser".
#[cfg(target_os = "windows")]
pub const DEFAULT_USER_AGENT: Option<&str> = None;
#[cfg(not(target_os = "windows"))]
pub const DEFAULT_USER_AGENT: Option<&str> =
    Some("Mozilla/5.0 (X11; Linux x86_64; rv:133.0) Gecko/20100101 Firefox/133.0");

pub const DEFAULT_URL: &str = "https://music.youtube.com/";

/// Discord application for Rich Presence (Discord shows its name after "Listening to").
/// Fixed on purpose: the play/pause icons are uploaded to exactly this application.
pub const DISCORD_CLIENT_ID: &str = "1581041575927095308";

/// Where the installed app looks for updates: the GitHub repository whose releases
/// carry the Velopack packages (https://github.com/owner/repo). None = no updates; stays
/// None while the repository is private, because the app cannot read private releases.
/// Can be replaced with `update_source` in config.json (also a URL or a local folder
/// with releases.win.json, for testing).
pub const UPDATE_SOURCE: Option<&str> = None;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct WindowState {
    /// Logical width/height of the client area.
    pub width: f64,
    pub height: f64,
    /// Physical position of the outer window corner (None = let the system choose).
    pub x: Option<i32>,
    pub y: Option<i32>,
    pub maximized: bool,
}

impl Default for WindowState {
    fn default() -> Self {
        Self {
            width: 1280.0,
            height: 800.0,
            x: None,
            y: None,
            maximized: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub window: WindowState,
    /// Closing the window only hides it to the tray (music keeps playing).
    pub close_to_tray: bool,
    /// Block ads.
    pub adblock: bool,
    /// On start, load the last played track paused at its old position
    /// (only if `start_url` is the default home page).
    pub resume_last_track: bool,
    /// Track progress as a bar on the taskbar button (Windows only).
    pub taskbar_progress: bool,
    /// Show what is playing in Discord (Rich Presence).
    pub discord_rpc: bool,
    /// Check for updates automatically and install them on quit (installed app only).
    pub auto_update: bool,
    /// Custom update source; None = `UPDATE_SOURCE`.
    pub update_source: Option<String>,
    /// Custom user agent; empty/None = default.
    pub user_agent: Option<String>,
    /// Start URL.
    pub start_url: String,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            window: WindowState::default(),
            close_to_tray: true,
            adblock: true,
            resume_last_track: true,
            taskbar_progress: true,
            discord_rpc: true,
            auto_update: true,
            update_source: None,
            user_agent: None,
            start_url: DEFAULT_URL.to_string(),
        }
    }
}

/// App directories (configuration + WebView data such as cookies/sign-in).
pub struct Paths {
    pub config_file: PathBuf,
    pub webview_data: PathBuf,
    /// Last played track (see `last_track.rs`).
    pub last_track: PathBuf,
}

/// App name for the data directories.
const APP_NAME: &str = "ytmusic-windows";
/// The name before the project was renamed; its data is moved over once (see `migrate_legacy`).
const LEGACY_NAME: &str = "ytmusic-desktop";

impl Paths {
    pub fn resolve() -> Self {
        let mut dirs = directories::ProjectDirs::from("dev", APP_NAME, APP_NAME);
        // YTMW_DATA_DIR: a separate directory for configuration + WebView data, e.g. to
        // test a second instance with a fresh profile next to the normal one.
        let override_dir = std::env::var_os("YTMW_DATA_DIR")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from);
        if override_dir.is_none() {
            if let (Some(new), Some(old)) = (&dirs, directories::ProjectDirs::from("dev", LEGACY_NAME, LEGACY_NAME)) {
                if !migrate_legacy(&old, new) {
                    // Not movable right now (e.g. the old version is still running and holds
                    // its WebView files): keep using the old folders, retry on the next start.
                    eprintln!("[config] Could not move the data from {LEGACY_NAME}, using it in place");
                    dirs = Some(old);
                }
            }
        }
        let (config_dir, data_dir) = match (&override_dir, &dirs) {
            (Some(dir), _) => (dir.clone(), dir.clone()),
            (None, Some(d)) => (d.config_dir().to_path_buf(), d.data_dir().to_path_buf()),
            (None, None) => {
                let fallback = std::env::current_dir()
                    .unwrap_or_else(|_| PathBuf::from("."))
                    .join(".ytmusic-windows");
                (fallback.clone(), fallback)
            }
        };
        let _ = fs::create_dir_all(&config_dir);
        let webview_data = data_dir.join("webview");
        let _ = fs::create_dir_all(&webview_data);
        // Leftover from older versions: icon cache, obsolete since the icon is embedded.
        let _ = fs::remove_file(data_dir.join("site-icon.rgba"));
        Self {
            config_file: config_dir.join("config.json"),
            last_track: data_dir.join("last-track.json"),
            webview_data,
        }
    }
}

/// Moves the data of builds from before the rename (sign-in, settings, last track) to
/// the new folders. Returns false if it had to stay where it is.
fn migrate_legacy(old: &directories::ProjectDirs, new: &directories::ProjectDirs) -> bool {
    // Data first (holds the WebView profile, the part that can be locked), then config;
    // on macOS both are the same folder. data_local only holds a cache (WebView2 loader).
    let required = [(old.data_dir(), new.data_dir()), (old.config_dir(), new.config_dir())];
    if !move_dirs(&required) {
        return false;
    }
    let _ = move_dir(old.data_local_dir(), new.data_local_dir());
    // Windows: the then empty %APPDATA%\ytmusic-desktop\ytmusic-desktop folders.
    for dir in [old.data_dir(), old.config_dir(), old.data_local_dir()] {
        remove_empty_parents(dir, LEGACY_NAME);
    }
    true
}

/// Moves each existing `from` to `to` unless `to` exists already. All or nothing: on an
/// error the folders moved so far are moved back.
fn move_dirs(pairs: &[(&Path, &Path)]) -> bool {
    let mut moved = Vec::new();
    for &(from, to) in pairs {
        match move_dir(from, to) {
            Ok(true) => moved.push((from, to)),
            Ok(false) => {}
            Err(e) => {
                eprintln!("[config] Moving {} failed: {e}", from.display());
                for (from, to) in moved.into_iter().rev() {
                    let _ = fs::rename(to, from);
                }
                return false;
            }
        }
    }
    true
}

fn move_dir(from: &Path, to: &Path) -> std::io::Result<bool> {
    if !from.is_dir() || to.exists() {
        return Ok(false);
    }
    if let Some(parent) = to.parent() {
        fs::create_dir_all(parent)?;
    }
    if let Err(e) = fs::rename(from, to) {
        // Do not leave the empty new folders behind.
        remove_empty_parents(to, APP_NAME);
        return Err(e);
    }
    eprintln!("[config] Moved {} to {}", from.display(), to.display());
    Ok(true)
}

/// Removes empty parent folders of `dir` as long as their name contains `name`.
fn remove_empty_parents(dir: &Path, name: &str) {
    let mut current = dir.parent();
    while let Some(d) = current.filter(|d| d.file_name().is_some_and(|n| n.to_string_lossy().contains(name))) {
        if fs::remove_dir(d).is_err() {
            break;
        }
        current = d.parent();
    }
}

impl Config {
    pub fn load(paths: &Paths) -> Self {
        match fs::read_to_string(&paths.config_file) {
            Ok(text) => serde_json::from_str(&text).unwrap_or_else(|e| {
                eprintln!("[config] Invalid configuration, using defaults: {e}");
                Config::default()
            }),
            Err(_) => Config::default(),
        }
    }

    pub fn save(&self, paths: &Paths) {
        match serde_json::to_string_pretty(self) {
            Ok(text) => {
                if let Err(e) = fs::write(&paths.config_file, text) {
                    eprintln!("[config] Saving failed: {e}");
                }
            }
            Err(e) => eprintln!("[config] Serialization failed: {e}"),
        }
    }

    /// User agent to set; `None` = leave the WebView's own one unchanged.
    pub fn user_agent(&self) -> Option<&str> {
        match self.user_agent.as_deref() {
            Some(ua) if !ua.trim().is_empty() => Some(ua),
            _ => DEFAULT_USER_AGENT,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_data_is_moved() {
        let root = std::env::temp_dir().join(format!("ytmw-migrate-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let old = root.join("ytmusic-desktop").join("ytmusic-desktop");
        let new = root.join("ytmusic-windows").join("ytmusic-windows");
        fs::create_dir_all(old.join("data").join("webview")).unwrap();
        fs::create_dir_all(old.join("config")).unwrap();
        fs::write(old.join("config").join("config.json"), "{}").unwrap();
        let (od, oc) = (old.join("data"), old.join("config"));
        let (nd, nc) = (new.join("data"), new.join("config"));
        assert!(move_dirs(&[(&od, &nd), (&oc, &nc)]));
        assert!(nd.join("webview").is_dir() && nc.join("config.json").is_file());
        remove_empty_parents(&od, LEGACY_NAME);
        assert!(
            !root.join("ytmusic-desktop").exists(),
            "empty legacy folders are removed"
        );
        // Second start: nothing left to move, nothing changes.
        assert!(move_dirs(&[(&od, &nd), (&oc, &nc)]));
        assert!(nc.join("config.json").is_file());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn failed_move_is_rolled_back() {
        let root = std::env::temp_dir().join(format!("ytmw-rollback-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let (a, b) = (root.join("old-a"), root.join("old-b"));
        fs::create_dir_all(&a).unwrap();
        fs::create_dir_all(&b).unwrap();
        // The target of b would be inside a file, so moving b fails.
        fs::write(root.join("blocker"), "").unwrap();
        let (na, nb) = (root.join("new-a"), root.join("blocker").join("new-b"));
        assert!(!move_dirs(&[(&a, &na), (&b, &nb)]));
        assert!(a.is_dir() && !na.exists(), "a was moved back");
        assert!(b.is_dir());
        assert!(
            root.join("blocker").is_file(),
            "only folders named like the app are removed"
        );
        let _ = fs::remove_dir_all(&root);
    }
}
