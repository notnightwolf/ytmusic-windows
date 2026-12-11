# ytmusic-windows

A small YouTube Music app for Windows, written in Rust.
It shows music.youtube.com in its own window and adds a few extras.

> Unofficial. Not made by YouTube or Google.

![Player](docs/screenshots/player.png)

![Settings](docs/screenshots/settings.png)

## Features

- Small native app (no Electron), stays signed in
- Media keys and Windows media controls
- Ad blocker
- Tray icon, keeps playing when closed (optional)
- Resumes the last song on start (optional)
- Shows what you listen to in Discord (optional)
- Taskbar: progress bar and play/pause/next buttons
- Updates itself (installed version only)

All options are in the settings: click the gear at the top right.

## Install

Download `YTMusicWindows-Setup.exe` from the releases and run it.
No admin rights needed.

- **Updates:** downloaded in the background, installed when you quit the app.
- **Uninstall:** Windows Settings → Apps → "YouTube Music".
  This also removes your sign-in and settings.

## Build

```bash
cargo run --release
```

More in [docs/building.md](docs/building.md).

## Docs

- [Configuration](docs/configuration.md)
- [Building and releases](docs/building.md)
- [How it works](docs/architecture.md)
- [Changelog](CHANGELOG.md)

## Credits

Made with [Claude](https://claude.ai) (Anthropic) using Claude Code.

## License

[MIT](LICENSE). YouTube is a trademark of Google LLC.
