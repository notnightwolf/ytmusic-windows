# Building

## Requirements

- Rust: <https://rustup.rs>
- Visual Studio Build Tools with "Desktop development with C++"

## Build

```bash
cargo run --release      # run it
cargo test               # tests
cargo fmt; cargo clippy  # before committing
```

The program ends up in `target\release\ytmusic-windows.exe`.
Debug builds (`cargo run`) have the browser dev tools (right-click → Inspect).

The code also builds on Linux and macOS, but without the installer, updates and
taskbar features.

## Installer

Once: install the .NET SDK, then `dotnet tool install -g vpk`.

```powershell
powershell -ExecutionPolicy Bypass -File scripts\package.ps1
```

Results in `target\velopack\Releases`:

| File | What it is |
|------|------------|
| `YTMusicWindows-Setup.exe` | Installer |
| `YTMusicWindows-Portable.zip` | Portable version (no updates) |
| `*.nupkg`, `*.nupkg.sig`, `releases.win.json` | Update files |

The version comes from `Cargo.toml`.

Never change the id `YTMusicWindows`, or installed apps stop getting updates.

## Signing key

Every update is signed. The app checks the signature before it downloads anything.

Create the key once:

```powershell
cargo run --bin sign-release -- keygen
```

It is saved to `%USERPROFILE%\.ytmusic-windows\update-signing-key.hex`.

For GitHub Actions, store it once as the secret `YTMW_UPDATE_KEY`:

```powershell
Get-Content "$env:USERPROFILE\.ytmusic-windows\update-signing-key.hex" -Raw | gh secret set YTMW_UPDATE_KEY
```

- **Never commit it.**
- **Back it up.** Without it you cannot ship updates anymore.

## Releases (GitHub Actions)

- **CI** checks every push: formatting, lints, tests.
- **Release** builds the installer and update files and publishes them.

To publish a new version:

1. Raise `version` in `Cargo.toml` and add a section to `CHANGELOG.md`
   (it becomes the release notes).
2. Commit and push.
3. Tag and push the tag:

   ```powershell
   git tag v0.1.1
   git push origin v0.1.1
   ```

The tag must match the version in `Cargo.toml`, otherwise the release stops.

Test run without publishing: Actions → Release → Run workflow. The files are then
available as a download on the run page.
