# How it works

The app is a window with a built-in browser (WebView2) that loads music.youtube.com.
Small scripts in the page talk to the Rust code:

- The page sends the player state (song, position, playing) to Rust.
- Rust updates the window title, tray, taskbar, media controls and Discord.
- Rust sends commands back (play, next, …).

Only music.youtube.com may change settings or start updates.

## Files

```
src/
  main.rs              window, tray, event loop
  config.rs            settings and data folders
  media.rs             media keys / Windows media controls
  discord.rs           Discord status
  taskbar.rs           taskbar progress bar and buttons
  last_track.rs        resume the last song
  single_instance.rs   only one app at a time
  icon.rs, icon_image.rs   app icon
  install.rs           installer hooks
  updater.rs           automatic updates
  update_sig.rs        update signatures
  webview2_shim.rs     WebView2 loader (GNU builds)
  bin/sign-release.rs  signs releases
  web/
    inject.js          player control
    settings.js        settings dialog
    adblock.js         ad blocker
assets/                logo, Discord icons, WebView2 loader
scripts/package.ps1    builds the installer
build.rs               puts the icon into the .exe
```

## Ad blocker

`adblock.js` removes ads from YouTube's data before the player sees them, blocks
ad servers and hides ad banners. If an ad still plays, it is muted and skipped.

When YouTube changes its page, the scripts in `src/web/` may need an update.

## Updates

1. Check for a new version (15 s after start, then every 6 hours).
2. Check its signature.
3. Download it.
4. Install it when the app quits, or right away with "Restart to update".

Delta updates are off: only full packages are checked against the signature.
