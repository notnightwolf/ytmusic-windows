# Builds the installer and the signed update files. See docs/building.md.
#
#   powershell -ExecutionPolicy Bypass -File scripts\package.ps1
#
# Output: target\velopack\Releases, and the program as dist\YouTube Music.exe.
$ErrorActionPreference = "Stop"
$root = Split-Path $PSScriptRoot -Parent
Set-Location $root

# Never change: Velopack finds installed copies (updates, uninstall) by this id.
$packId = "YTMusicWindows"
# Same value as install::AUMID in src/install.rs.
$aumid = "YTMusicWindows.App"
$title = "YouTube Music"
$exe = "YouTube Music.exe"

$version = (Select-String -Path Cargo.toml -Pattern '^version\s*=\s*"([^"]+)"').Matches[0].Groups[1].Value
Write-Host "Version $version"

cargo build --release
if ($LASTEXITCODE -ne 0) { throw "cargo build failed" }

# Cargo does not allow spaces in binary names, so the .exe is renamed here.
$stage = "target\velopack\pack"
Remove-Item -Recurse -Force $stage -ErrorAction SilentlyContinue
New-Item -ItemType Directory -Force $stage | Out-Null
Copy-Item "target\release\ytmusic-windows.exe" (Join-Path $stage $exe)

# The multi-size .ico that build.rs generated (for Setup.exe and Update.exe).
$ico = Get-ChildItem "target\release\build" -Recurse -Filter "ytmusic.ico" | Sort-Object LastWriteTime | Select-Object -Last 1
if (-not $ico) { throw "ytmusic.ico not found (build.rs output)" }

# vpk refuses a version that is already in the output folder, so every build starts
# fresh. No previous release is needed: the app uses full packages only (no deltas,
# see docs/building.md).
$out = "target\velopack\Releases"
Remove-Item -Recurse -Force $out -ErrorAction SilentlyContinue

# vpk targets .NET 8; this lets it run on a newer runtime too.
$env:DOTNET_ROLL_FORWARD = "Major"
vpk pack `
    --packId $packId `
    --packVersion $version `
    --runtime win-x64 `
    --packDir $stage `
    --mainExe $exe `
    --packTitle $title `
    --packAuthors "ytmusic-windows" `
    --icon $ico.FullName `
    --aumid $aumid `
    --shortcuts "Desktop,StartMenuRoot" `
    --outputDir $out
if ($LASTEXITCODE -ne 0) { throw "vpk pack failed" }

# Simpler names without Velopack's channel ("-win-"). Updates only use the .nupkg and
# releases.win.json, so these two files can be renamed freely.
foreach ($kind in "Setup.exe", "Portable.zip") {
    $from = "$packId-win-$kind"
    Rename-Item (Join-Path $out $from) "$packId-$kind"
    $assets = Join-Path $out "assets.win.json"
    (Get-Content $assets -Raw).Replace($from, "$packId-$kind") | Set-Content $assets -NoNewline
}

# Signature per full package (<package>.sig), checked by the app before it downloads
# an update. Key: YTMW_UPDATE_KEY or %USERPROFILE%\.ytmusic-windows\update-signing-key.hex
# (see src/bin/sign-release.rs). Upload the .sig files together with the release.
cargo run --quiet --release --bin sign-release -- sign $out
if ($LASTEXITCODE -ne 0) { throw "signing failed" }
New-Item -ItemType Directory -Force dist | Out-Null
Copy-Item (Join-Path $stage $exe) (Join-Path "dist" $exe) -Force
Get-ChildItem $out | Format-Table Name, Length
