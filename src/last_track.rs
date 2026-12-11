//! Last played track: reported continuously by the injected script, saved to
//! `last-track.json` (data directory) and restored paused at its old position
//! on the next start.

use serde::{Deserialize, Serialize};
use std::path::Path;
use std::time::{Duration, Instant};

/// How often the position is written to disk at most (track changes, pause and
/// quitting are saved immediately).
const SAVE_INTERVAL: Duration = Duration::from_secs(15);

/// This close to the end, start the track from the beginning instead of the old position.
const END_MARGIN_SECS: f64 = 5.0;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LastTrack {
    pub video_id: String,
    pub playlist_id: Option<String>,
    pub position: f64,
    pub duration: f64,
}

/// YouTube IDs consist only of letters, digits, `-` and `_`. Anything else is
/// rejected before it can end up in a URL or a script.
fn valid_id(s: &str, max_len: usize) -> bool {
    !s.is_empty() && s.len() <= max_len && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

impl LastTrack {
    /// Validates and normalizes reported or loaded values.
    pub fn sanitized(mut self) -> Option<Self> {
        if !valid_id(&self.video_id, 32) {
            return None;
        }
        self.playlist_id = self.playlist_id.filter(|p| valid_id(p, 128));
        if !self.duration.is_finite() || self.duration < 0.0 {
            self.duration = 0.0;
        }
        if !self.position.is_finite() || self.position < 0.0 {
            self.position = 0.0;
        }
        Some(self)
    }

    pub fn load(path: &Path) -> Option<Self> {
        let text = std::fs::read_to_string(path).ok()?;
        serde_json::from_str::<Self>(&text).ok()?.sanitized()
    }

    fn save(&self, path: &Path) {
        match serde_json::to_string_pretty(self) {
            Ok(text) => {
                if let Err(e) = std::fs::write(path, text) {
                    eprintln!("[last-track] Saving failed: {e}");
                }
            }
            Err(e) => eprintln!("[last-track] Serialization failed: {e}"),
        }
    }

    /// Start position: from the beginning if it was close to the end.
    fn resume_position(&self) -> f64 {
        if self.duration > 0.0 && self.position > self.duration - END_MARGIN_SECS {
            0.0
        } else {
            self.position
        }
    }

    /// Watch URL that opens the track with its playlist (for the queue).
    pub fn url(&self) -> String {
        match &self.playlist_id {
            Some(list) => format!("https://music.youtube.com/watch?v={}&list={}", self.video_id, list),
            None => format!("https://music.youtube.com/watch?v={}", self.video_id),
        }
    }

    /// Init script for the page (`window.__YTMW_RESUME`, evaluated in inject.js).
    pub fn resume_script(&self) -> String {
        let data = serde_json::json!({ "video_id": self.video_id, "position": self.resume_position() });
        format!("window.__YTMW_RESUME = {data};")
    }
}

/// Holds the last reported track and writes it to disk, throttled.
pub struct Tracker {
    current: Option<LastTrack>,
    saved: Option<LastTrack>,
    last_write: Instant,
}

impl Tracker {
    pub fn new(initial: Option<LastTrack>) -> Self {
        Self {
            saved: initial.clone(),
            current: initial,
            last_write: Instant::now(),
        }
    }

    /// New report from the page. `paused` = currently paused (save immediately).
    pub fn update(&mut self, track: LastTrack, paused: bool, path: &Path) {
        let Some(track) = track.sanitized() else { return };
        let changed_title = self
            .saved
            .as_ref()
            .is_none_or(|s| s.video_id != track.video_id || s.playlist_id != track.playlist_id);
        self.current = Some(track);
        if changed_title || paused || self.last_write.elapsed() >= SAVE_INTERVAL {
            self.flush(path);
        }
    }

    /// Write any unsaved state (e.g. when quitting).
    pub fn flush(&mut self, path: &Path) {
        if self.current.is_some() && self.current != self.saved {
            if let Some(t) = &self.current {
                t.save(path);
            }
            self.saved = self.current.clone();
        }
        self.last_write = Instant::now();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track(id: &str, list: Option<&str>, pos: f64, dur: f64) -> LastTrack {
        LastTrack {
            video_id: id.into(),
            playlist_id: list.map(Into::into),
            position: pos,
            duration: dur,
        }
    }

    #[test]
    fn rejects_bad_ids() {
        assert!(track("k2qgadSvNyU", None, 1.0, 2.0).sanitized().is_some());
        assert!(track("", None, 0.0, 0.0).sanitized().is_none());
        assert!(track("abc&list=x", None, 0.0, 0.0).sanitized().is_none());
        assert!(track("abc\";alert(1)//", None, 0.0, 0.0).sanitized().is_none());
        let t = track("k2qgadSvNyU", Some("LM&x=1"), f64::NAN, -3.0)
            .sanitized()
            .unwrap();
        assert_eq!(t.playlist_id, None);
        assert_eq!((t.position, t.duration), (0.0, 0.0));
    }

    #[test]
    fn url_and_script() {
        let t = track("k2qgadSvNyU", Some("LM"), 95.5, 225.0);
        assert_eq!(t.url(), "https://music.youtube.com/watch?v=k2qgadSvNyU&list=LM");
        assert_eq!(
            t.resume_script(),
            r#"window.__YTMW_RESUME = {"position":95.5,"video_id":"k2qgadSvNyU"};"#
        );
        // Close to the end: from the beginning
        assert!(track("k2qgadSvNyU", None, 222.0, 225.0)
            .resume_script()
            .contains("\"position\":0.0"));
    }

    #[test]
    fn tracker_throttles_and_flushes() {
        let dir = std::env::temp_dir().join(format!("ytmw-lt-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("last-track.json");
        let mut tr = Tracker::new(None);
        tr.update(track("aaaaaaaaaaa", Some("LM"), 1.0, 100.0), false, &path); // new track: immediately
        assert_eq!(LastTrack::load(&path).unwrap().position, 1.0);
        tr.update(track("aaaaaaaaaaa", Some("LM"), 6.0, 100.0), false, &path); // throttled
        assert_eq!(LastTrack::load(&path).unwrap().position, 1.0);
        tr.update(track("aaaaaaaaaaa", Some("LM"), 7.0, 100.0), true, &path); // pause: immediately
        assert_eq!(LastTrack::load(&path).unwrap().position, 7.0);
        tr.update(track("aaaaaaaaaaa", Some("LM"), 12.0, 100.0), false, &path);
        tr.flush(&path); // quitting
        assert_eq!(LastTrack::load(&path).unwrap().position, 12.0);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
