//! System media controls integration (media keys, lock screen, "Now Playing"):
//! MPRIS on Linux, SMTC on Windows, MediaPlayer on macOS.

use serde::Deserialize;
use souvlaki::{MediaControlEvent, MediaControls, MediaMetadata, MediaPlayback, MediaPosition, PlatformConfig};
use std::ffi::c_void;
use std::time::Duration;

/// Playback state as reported by the injected script.
#[derive(Debug, Clone, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct PlayerState {
    pub title: String,
    pub artist: String,
    pub album: String,
    pub artwork: String,
    pub playing: bool,
    pub position: f64,
    pub duration: f64,
    /// YouTube video ID of the current track (for links, e.g. in Discord).
    pub video_id: String,
}

impl PlayerState {
    pub fn has_track(&self) -> bool {
        !self.title.is_empty()
    }

    /// Short form "Title – Artist" for the window title and tray.
    pub fn display(&self) -> Option<String> {
        if !self.has_track() {
            return None;
        }
        Some(if self.artist.is_empty() {
            self.title.clone()
        } else {
            format!("{} – {}", self.title, self.artist)
        })
    }
}

pub struct Media {
    controls: Option<MediaControls>,
    last_meta: Option<(String, String, String, String, u64)>,
}

impl Media {
    /// Initializes the media controls. If that fails (e.g. no D-Bus), the app
    /// keeps running without this feature.
    pub fn new(hwnd: Option<*mut c_void>, on_event: impl Fn(MediaControlEvent) + Send + 'static) -> Self {
        let config = PlatformConfig {
            dbus_name: "ytmusic_windows",
            display_name: "YouTube Music",
            hwnd,
        };
        let controls = match MediaControls::new(config) {
            Ok(mut c) => match c.attach(on_event) {
                Ok(()) => Some(c),
                Err(e) => {
                    eprintln!("[media] Media controls unavailable: {e:?}");
                    None
                }
            },
            Err(e) => {
                eprintln!("[media] Media controls unavailable: {e:?}");
                None
            }
        };
        Self {
            controls,
            last_meta: None,
        }
    }

    pub fn update(&mut self, s: &PlayerState) {
        let Some(controls) = self.controls.as_mut() else { return };

        let meta_key = (
            s.title.clone(),
            s.artist.clone(),
            s.album.clone(),
            s.artwork.clone(),
            s.duration.round() as u64,
        );
        if self.last_meta.as_ref() != Some(&meta_key) {
            let duration = (s.duration > 0.0).then(|| Duration::from_secs_f64(s.duration));
            let res = controls.set_metadata(MediaMetadata {
                title: non_empty(&s.title),
                artist: non_empty(&s.artist),
                album: non_empty(&s.album),
                cover_url: non_empty(&s.artwork),
                duration,
            });
            if let Err(e) = res {
                eprintln!("[media] Could not set metadata: {e:?}");
            }
            self.last_meta = Some(meta_key);
        }

        let progress = Some(MediaPosition(Duration::from_secs_f64(s.position.max(0.0))));
        let playback = if !s.has_track() {
            MediaPlayback::Stopped
        } else if s.playing {
            MediaPlayback::Playing { progress }
        } else {
            MediaPlayback::Paused { progress }
        };
        if let Err(e) = controls.set_playback(playback) {
            eprintln!("[media] Could not set playback state: {e:?}");
        }
    }
}

fn non_empty(s: &str) -> Option<&str> {
    (!s.is_empty()).then_some(s)
}
