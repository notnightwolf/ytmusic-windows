// Ad blocker for YouTube Music. Runs before the page's own scripts.
//
// Layers:
//  1. Strip ad data from YouTube API responses (adPlacements, playerAds,
//     adSlots …) before the player sees it.
//  2. Block requests to ad/tracking servers (fetch, XMLHttpRequest, sendBeacon).
//  3. Hide ad and upsell elements with CSS.
//  4. Fallback: if an ad plays anyway, mute and skip it.
//
// On/off: window.__YTMW_ADBLOCK_DEFAULT (from config.json) or sessionStorage
// "ytmw-adblock" (set by the settings dialog, lasts until the app quits).
(() => {
  if (window.__ytmwAdblock || window.top !== window) return;

  let enabled = !!window.__YTMW_ADBLOCK_DEFAULT;
  try {
    const v = sessionStorage.getItem("ytmw-adblock");
    if (v !== null) enabled = v === "1";
  } catch (_) {}
  window.__ytmwAdblock = { enabled, pruned: 0, blocked: 0, skipped: 0 };
  if (!enabled) return;
  const stats = window.__ytmwAdblock;

  // ---------- 1. Strip ad data from API responses ----------
  const AD_KEYS = ["adPlacements", "playerAds", "adSlots", "adBreakHeartbeatParams"];
  const NESTED = ["playerResponse", "response"];

  function prune(obj, depth = 0) {
    if (!obj || typeof obj !== "object" || depth > 3) return obj;
    if (Array.isArray(obj)) {
      for (const item of obj) prune(item, depth + 1);
      return obj;
    }
    for (const k of AD_KEYS) {
      if (Object.prototype.hasOwnProperty.call(obj, k)) {
        delete obj[k];
        stats.pruned++;
      }
    }
    for (const k of NESTED) {
      if (obj[k] && typeof obj[k] === "object") prune(obj[k], depth + 1);
    }
    return obj;
  }
  window.__ytmwAdblock.prune = prune;

  const origParse = JSON.parse;
  JSON.parse = function (...args) {
    const result = origParse.apply(this, args);
    try {
      prune(result);
    } catch (_) {}
    return result;
  };

  if (typeof Response !== "undefined") {
    const origJson = Response.prototype.json;
    Response.prototype.json = function (...args) {
      return origJson.apply(this, args).then((r) => {
        try {
          prune(r);
        } catch (_) {}
        return r;
      });
    };
  }

  // Clean values the page sets as global variables when they are assigned.
  for (const name of ["ytInitialPlayerResponse", "ytInitialData"]) {
    let value;
    try {
      Object.defineProperty(window, name, {
        configurable: true,
        get: () => value,
        set: (v) => {
          value = prune(v);
        },
      });
    } catch (_) {}
  }

  // ---------- 2. Block ad/tracking requests ----------
  const BLOCKED_HOSTS =
    /(^|\.)(doubleclick\.net|googlesyndication\.com|googleadservices\.com|google-analytics\.com|googletagservices\.com|imasdk\.googleapis\.com)$/i;
  const BLOCKED_PATHS = /\/(pagead\/|api\/stats\/ads|ptracking|get_midroll_|ad_data_|youtubei\/v1\/log_event\?.*adSignals)/i;

  function isBlocked(url) {
    try {
      const u = new URL(url, location.href);
      return BLOCKED_HOSTS.test(u.hostname) || BLOCKED_PATHS.test(u.pathname + u.search);
    } catch (_) {
      return false;
    }
  }
  window.__ytmwAdblock.isBlocked = isBlocked;

  if (typeof window.fetch === "function") {
    const origFetch = window.fetch;
    window.fetch = function (input, init) {
      const url = typeof input === "string" ? input : input && input.url;
      if (url && isBlocked(url)) {
        stats.blocked++;
        return Promise.resolve(new Response(null, { status: 204 }));
      }
      return origFetch.call(this, input, init);
    };
  }

  if (navigator.sendBeacon) {
    const origBeacon = navigator.sendBeacon.bind(navigator);
    navigator.sendBeacon = (url, data) => {
      if (isBlocked(url)) {
        stats.blocked++;
        return true;
      }
      return origBeacon(url, data);
    };
  }

  if (typeof XMLHttpRequest !== "undefined") {
    const origOpen = XMLHttpRequest.prototype.open;
    const origSend = XMLHttpRequest.prototype.send;
    XMLHttpRequest.prototype.open = function (method, url, ...rest) {
      this.__ytmwBlocked = isBlocked(String(url));
      return origOpen.call(this, method, url, ...rest);
    };
    XMLHttpRequest.prototype.send = function (...args) {
      if (this.__ytmwBlocked) {
        stats.blocked++;
        try {
          this.abort();
        } catch (_) {}
        return;
      }
      return origSend.apply(this, args);
    };
  }

  // ---------- 3. Hide ad/upsell elements ----------
  const CSS = `
    ytmusic-mealbar-promo-renderer,
    ytmusic-statement-banner-renderer,
    ytmusic-banner-promo-renderer,
    ytmusic-display-ad-renderer,
    ytmusic-player-bar .ad-badge,
    #player-ads,
    .ytp-ad-module,
    .ytp-ad-overlay-container,
    .ytp-ad-image-overlay,
    .ytp-ad-text-overlay,
    tp-yt-paper-dialog:has(ytmusic-mealbar-promo-renderer) { display: none !important; }
  `;
  function addStyle() {
    if (document.getElementById("ytmw-adblock-style")) return;
    const style = document.createElement("style");
    style.id = "ytmw-adblock-style";
    style.textContent = CSS;
    (document.head || document.documentElement).appendChild(style);
  }
  if (typeof document !== "undefined") {
    if (document.documentElement) addStyle();
    else document.addEventListener("DOMContentLoaded", addStyle);
  }

  // ---------- 4. Fallback: skip a running ad ----------
  let mutedByUs = false;
  function skipRunningAd() {
    const player = document.querySelector("#movie_player");
    const v = document.querySelector("video");
    const adShowing = !!player && (player.classList.contains("ad-showing") || player.classList.contains("ad-interrupting"));
    if (adShowing && v) {
      if (!v.muted) {
        v.muted = true;
        mutedByUs = true;
      }
      const skip = document.querySelector(
        ".ytp-ad-skip-button, .ytp-ad-skip-button-modern, .ytp-skip-ad-button, button[id^='skip-button']"
      );
      if (skip) skip.click();
      else if (isFinite(v.duration) && v.duration > 0) v.currentTime = v.duration;
      stats.skipped++;
    } else if (mutedByUs && v) {
      v.muted = false;
      mutedByUs = false;
    }
  }
  if (typeof document !== "undefined") setInterval(skipRunningAd, 500);
})();
