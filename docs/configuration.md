# Configuration

Most options are in the app: click the gear at the top right, or "Settings" in the tray.

They are saved in `%APPDATA%\ytmusic-windows\ytmusic-windows\config\config.json`:

```json
{
  "close_to_tray": true,
  "adblock": true,
  "resume_last_track": true,
  "taskbar_progress": true,
  "discord_rpc": true,
  "auto_update": true,
  "update_source": null,
  "user_agent": null,
  "start_url": "https://music.youtube.com/"
}
```

Only in the file, not in the app:

- `update_source`: where to look for updates. `null` = the official releases.
  A local folder also works, for testing.
- `user_agent`: leave it `null`. A wrong user agent makes YouTube stop playback
  after a few seconds.
- `start_url`: the page that opens on start.

## Sign out / reset

Delete `%APPDATA%\ytmusic-windows`. This removes your sign-in and all settings.

## Test profile

Set `YTMW_DATA_DIR` to a folder to start a separate, clean instance:

```powershell
$env:YTMW_DATA_DIR = "C:\temp\test-profile"; & ".\YouTube Music.exe"
```
