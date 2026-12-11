//! Installation via Velopack: installer and uninstall (updates: `updater.rs`).
//!
//! `vpk pack` (see `scripts/package.ps1`) builds a per-user installer from the release
//! build. Installed, the app lives in `%LOCALAPPDATA%\YTMusicWindows`, with shortcuts in
//! the Start menu and on the desktop and an entry in Settings → Apps → Installed apps.
//! Velopack runs the app with `--veloapp-*` arguments for its hooks; `startup()`
//! handles them and exits.
//! Not installed (portable .exe, `cargo run`), `startup()` does nothing.

use std::{path::PathBuf, time::Duration};

// The Velopack package id "YTMusicWindows" (`vpk pack -u`, also the install folder
// name) lives in scripts/package.ps1. It must stay the same forever, otherwise updates
// and uninstall no longer find installed copies.

/// AppUserModelID of the installed app. The shortcuts get the same one
/// (`vpk pack --aumid` in scripts/package.ps1), so the running window and a pinned
/// shortcut share one taskbar entry.
pub const AUMID: &str = "YTMusicWindows.App";

/// Has to run first in `main()`, before the single-instance lock: a hook call
/// (e.g. `--veloapp-uninstall` while the app is running) must not merely bring the
/// running window to the front. Exits the process for hook calls.
pub fn startup() {
    let mut app = velopack::VelopackApp::build();
    #[cfg(target_os = "windows")]
    {
        app = app.set_app_user_model_id(AUMID);
    }
    // Hooks may not show any UI and are killed after 30 s, so there is no
    // "keep your data?" question: uninstalling removes everything.
    app.on_before_uninstall_fast_callback(|_| remove_app_data()).run();
}

/// Deletes configuration, sign-in/WebView data and the last track.
fn remove_app_data() {
    for path in app_data_paths() {
        remove_with_retry(&path);
    }
}

/// Everything the app stores outside its install folder.
fn app_data_paths() -> Vec<PathBuf> {
    // Test profile: only what the app itself created there, never the whole folder.
    if let Some(dir) = std::env::var_os("YTMW_DATA_DIR")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
    {
        return ["config.json", "last-track.json", "webview"]
            .iter()
            .map(|f| dir.join(f))
            .collect();
    }
    let Some(dirs) = directories::ProjectDirs::from("dev", "ytmusic-windows", "ytmusic-windows") else {
        return Vec::new();
    };
    // Windows: %APPDATA%\ytmusic-windows\ytmusic-windows and the same under
    // %LOCALAPPDATA%; elsewhere the config/data folders themselves.
    let mut paths: Vec<PathBuf> = [dirs.config_dir(), dirs.data_dir(), dirs.data_local_dir()]
        .iter()
        .map(|p| {
            if cfg!(target_os = "windows") {
                p.parent().unwrap_or(p)
            } else {
                p
            }
            .to_path_buf()
        })
        .filter(|p| p.ends_with("ytmusic-windows"))
        .collect();
    paths.sort();
    paths.dedup();
    paths
}

/// WebView2 processes may still hold files for a moment after the app exits.
fn remove_with_retry(path: &std::path::Path) {
    for _ in 0..20 {
        let result = if path.is_dir() {
            std::fs::remove_dir_all(path)
        } else {
            std::fs::remove_file(path)
        };
        match result {
            Ok(()) => break,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => break,
            Err(_) => std::thread::sleep(Duration::from_millis(500)),
        }
    }
    // Remove the then empty "ytmusic-windows" vendor folder (fails if anything is left).
    if let Some(parent) = path.parent().filter(|p| p.ends_with("ytmusic-windows")) {
        let _ = std::fs::remove_dir(parent);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn data_paths_are_only_ours() {
        if std::env::var_os("YTMW_DATA_DIR").is_some() {
            return;
        }
        let paths = app_data_paths();
        assert!(!paths.is_empty());
        // Never a shared folder like %APPDATA% itself.
        assert!(paths.iter().all(|p| p.ends_with("ytmusic-windows")), "{paths:?}");
    }
}
