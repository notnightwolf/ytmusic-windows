// Injected into every page. Provides control functions (window.__ytmw) and
// reports the playback state to the Rust side via IPC.
(() => {
  if (window.__ytmw || window.top !== window) return;

  const q = (sel) => document.querySelector(sel);
  const video = () => q("video");
  const click = (sel) => {
    const el = q(sel);
    if (el) el.click();
    return !!el;
  };
  const send = (msg) => {
    try {
      window.ipc.postMessage(JSON.stringify(msg));
    } catch (_) {}
  };

  // While music plays, YouTube Music asks "Reload site? Changes you made may not be
  // saved." (beforeunload). When the app reloads on purpose, that prompt is skipped:
  // this listener is registered before any of the page's own (init scripts run first),
  // so stopImmediatePropagation keeps them from running. Closing or navigating away
  // otherwise behaves as before.
  let reloading = false;
  window.addEventListener(
    "beforeunload",
    (e) => {
      if (reloading) e.stopImmediatePropagation();
    },
    true,
  );

  window.__ytmw = {
    reload() {
      reloading = true;
      location.reload();
    },
    playPause() {
      const v = video();
      if (!v || !v.src) return click("ytmusic-player-bar #play-pause-button");
      v.paused ? v.play() : v.pause();
    },
    play() {
      const v = video();
      if (v && v.paused) v.play();
    },
    pause() {
      const v = video();
      if (v && !v.paused) v.pause();
    },
    next() {
      click("ytmusic-player-bar .next-button");
    },
    previous() {
      click("ytmusic-player-bar .previous-button");
    },
    seekTo(seconds) {
      const v = video();
      if (v) v.currentTime = Math.max(0, seconds);
    },
    seekBy(delta) {
      const v = video();
      if (v) v.currentTime = Math.max(0, v.currentTime + delta);
    },
  };

  const text = (sel) => (q(sel)?.textContent || "").trim();

  function state() {
    const v = video();
    const md = navigator.mediaSession ? navigator.mediaSession.metadata : null;
    let artwork = "";
    if (md && md.artwork && md.artwork.length) {
      artwork = md.artwork[md.artwork.length - 1].src || "";
    } else {
      artwork = q("ytmusic-player-bar .image")?.src || "";
    }
    const byline = text("ytmusic-player-bar .byline").split("•").map((s) => s.trim());
    return {
      type: "state",
      title: (md && md.title) || text("ytmusic-player-bar .title"),
      artist: (md && md.artist) || byline[0] || "",
      // Byline: songs "Artist • Album • Year", videos "Artist • 3.3B views • 18M likes".
      // Only with a year is the second part an album (independent of the UI language).
      album: (md && md.album) || (/^\d{4}$/.test(byline[2] || "") ? byline[1] : ""),
      artwork,
      playing: !!v && !v.paused && !v.ended,
      position: v ? v.currentTime || 0 : 0,
      duration: v && isFinite(v.duration) ? v.duration : 0,
      video_id: videoId(),
    };
  }

  function videoId() {
    const p = q("#movie_player");
    try {
      return (p && p.getVideoData && (p.getVideoData() || {}).video_id) || "";
    } catch (_) {
      return "";
    }
  }

  let lastKey = "";
  function report(force) {
    const s = state();
    // Keep the position out of the key, otherwise this would send every second.
    const key = [s.title, s.artist, s.album, s.artwork, s.playing, Math.round(s.duration), s.video_id].join("|");
    if (force || key !== lastKey) {
      lastKey = key;
      send(s);
    }
  }

  // ---------- Remember the last track and restore it on start ----------
  // Rust saves what is reported here (last-track.json), opens the matching watch URL
  // on the next start and sets window.__YTMW_RESUME. The track is then loaded paused
  // at its old position.
  const player = () => q("#movie_player");
  const R = window.__YTMW_RESUME;
  let restoring = !!(R && R.video_id);
  // Only once per app start (init scripts run again on "Reload" too).
  try {
    if (restoring && sessionStorage.getItem("ytmw-resumed")) restoring = false;
    else if (restoring) sessionStorage.setItem("ytmw-resumed", "1");
  } catch (_) {}

  if (restoring) {
    const finish = () => {
      restoring = false;
      document.removeEventListener("play", onPlay, true);
    };
    // Media events do not bubble, but they reach the document in the capture phase:
    // this works even before the <video> element exists.
    function onPlay(e) {
      if (!restoring || !(e.target instanceof HTMLMediaElement)) return;
      const p = player();
      const id = p && p.getVideoData ? (p.getVideoData() || {}).video_id : null;
      if (id && id !== R.video_id) return finish(); // different track: do not interfere
      e.target.pause(); // synchronously in the play event, before any sound is output
      if (!id) return; // player not ready yet: try again on the next play
      finish();
      if (p.pauseVideo) p.pauseVideo();
      if (R.position > 1 && p.seekTo) p.seekTo(R.position, true);
    }
    document.addEventListener("play", onPlay, true);
    setTimeout(finish, 60000); // in case the page never plays
  }

  let lastTrack = null;
  function reportTrack() {
    if (restoring) return; // otherwise position 0 would be reported briefly
    const p = player();
    const v = video();
    if (!p || !p.getVideoData || !v) return;
    const d = p.getVideoData() || {};
    if (!d.video_id) return;
    const t = {
      type: "track",
      video_id: d.video_id,
      playlist_id: (p.getPlaylistId && p.getPlaylistId()) || d.list || null,
      position: v.currentTime || 0,
      duration: isFinite(v.duration) ? v.duration : 0,
      playing: !v.paused,
    };
    const l = lastTrack;
    if (l && l.video_id === t.video_id && l.playlist_id === t.playlist_id && l.playing === t.playing && Math.abs(l.position - t.position) < 1) return;
    lastTrack = t;
    send(t);
  }

  const hooked = new WeakSet();
  function hookVideo() {
    const v = video();
    if (!v || hooked.has(v)) return;
    hooked.add(v);
    for (const ev of ["play", "pause", "ended", "durationchange", "loadedmetadata"]) {
      v.addEventListener(ev, () => report(false));
    }
    v.addEventListener("seeked", () => report(true));
    v.addEventListener("pause", reportTrack);
  }

  setInterval(() => {
    hookVideo();
    report(false);
    reportTrack();
  }, 1000);
})();
