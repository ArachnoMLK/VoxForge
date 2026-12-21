# VoxForge

Real-time voice changer and soundboard for Windows, written in Rust (egui for the window, WASAPI for audio,
Media Foundation for decoding). The UI is in French.

```
microphone (WASAPI shared, 10 ms blocks)
  -> input gain / mute
  -> effect chain (gate, pitch, whisper, robot, distortion, 8-bit, radio, muffle, EQ,
                   chorus, flanger, vibrato, tremolo, echo, reverb)
  -> + soundboard mix
  -> soft limiter
  -> virtual cable (e.g. "CABLE Input" from VB-Cable)  -> Discord / games / OBS
  -> optional headphone monitor
```

## Build and run

Needs Rust (stable) for Windows.

```
cargo run --release
```

`cargo test` runs the unit tests. Debug builds are optimised enough for the audio to keep up in real time.

## Sending the voice to other apps

VoxForge plays into a virtual audio cable. Install VB-Cable (free, vb-audio.com/Cable), restart,
pick "CABLE Input" as the VoxForge output, then pick "CABLE Output" as the microphone in Discord/OBS/games.
Settings > "Installer le câble virtuel" downloads the official VB-Cable pack, checks the setup's Authenticode
signature (VB-Audio's author) and starts it; Windows asks for permission and the setup installs the driver.
Without a cable, enable "M'écouter dans le casque" to hear the result.

## Soundboards

- Built-in boards ("Classiques", "Mèmes", "Rétro jeux") are synthesised in code: no third-party recordings ship with the app.
- User boards are folders under `%AppData%\VoxForge\Boards`; add files, drop files or folders, or paste a link.
- Links: a direct audio file is downloaded over HTTP; pages (YouTube, SoundCloud…) use `yt-dlp` if the user installed it.
  The sound is then saved in the board. Clips can be up to 10 minutes long, so music works too.
  When yt-dlp is missing (or fails), the dialog offers "Installer yt-dlp" / "Mettre à jour yt-dlp", which runs
  `winget install|upgrade --id yt-dlp.yt-dlp` in a visible console, only on that click, then retries the link.
- Playback: click a playing pad to pause it, click again to resume. "Pause" pauses or resumes every sound
  (hotkey Ctrl+Alt+P on new installs); right-click a pad for "Arrêter ce son".

## Sources (sounds and music from the web)

The "Sources" page searches websites and adds what you pick to a board (`src/sources.rs`):

- **MyInstants** (myinstants.com): trending lists, categories and search; pages are parsed from the HTML
  (`play('/media/sounds/…')` buttons). Only paths allowed by the site's robots.txt are used.
- **101soundboards** (101soundboards.com): popular boards and sound search, read from the pages' schema.org
  `AudioObject` data. "Importer toute la soundboard" creates a board of the same name with every sound.
  Since late 2026 the site only lets browsers in (Cloudflare challenge); VoxForge then says so plainly and
  does not try to get around it.
- **Musiques**: YouTube search through yt-dlp (`ytsearchN:`), tracks up to the 10-minute pad limit; the audio is
  extracted by yt-dlp like a pasted link. If yt-dlp is missing, the page offers the winget install button.

▶ plays a sound in the headphones before adding it; downloads are cached in `%AppData%\VoxForge\Cache\Sources`
and shared between preview and add. Sounds belong to their authors.

## Test profile

Set `VOXFORGE_PROFILE=test` before starting a build to run it next to the installed app: it uses
`%AppData%\VoxForge-test`, its own single-instance lock, and never auto-updates.

## Updates and releases

VoxForge checks `https://api.github.com/repos/ArachnoMLK/VoxForge/releases/latest` at start and every 6 hours
(Settings > "Mises à jour automatiques", on by default). A newer release is downloaded in the background,
checked (SHA-256 file, and the version written in the new `VoxForge.exe` must match the tag), then put in place
when VoxForge quits: the running program is renamed, the new one takes its name, and the old one is deleted at
the next start. The title-bar button installs it and restarts at once.
The repository (or at least its releases) must be public: the check does not sign in to GitHub.

The package also holds an empty .NET `VoxForge.dll` carrying the release version: the updater of the older
.NET versions (0.5, 0.6) requires it, so they can move to the Rust version. At its first start the Rust version
deletes the files the .NET version left (`NAudio*.dll`, `VoxForge.dll`, `*.runtimeconfig.json`…).

To publish a release: bump `version` in `Cargo.toml`, commit, push, then

```
powershell -ExecutionPolicy Bypass -File tools/publish-release.ps1 -Upload
```

It builds `publish/VoxForge-win-x64.zip` plus its `.sha256` and creates the GitHub release `vX.Y.Z`.

## Layout

- `src/main.rs` start: single instance, then the window.
- `src/ui.rs` the pages and dialogs; `src/theme.rs` colours, fonts (the user's own Segoe UI) and widgets.
- `src/core.rs` everything the window can ask for; slow work runs on worker threads, never on the window's.
- `src/audio/engine.rs` capture, processing and output on the WASAPI threads.
- `src/audio/effects.rs` the effects and their settings; `src/audio/voices.rs` ready-made voices.
- `src/audio/soundboard.rs` pad playback mixer; `src/audio/packs.rs` the built-in synthesised boards.
- `src/audio/decode.rs` file decoding (Media Foundation); `src/audio/devices.rs` audio devices.
- `src/boards.rs` user soundboards: one folder per board under `%AppData%\VoxForge\Boards`.
- `src/settings.rs` settings in `%AppData%\VoxForge\settings.json` (same file as the .NET versions).
- `src/hotkey.rs` hotkey names; `src/shell.rs` system-wide hotkeys, notification-area icon, single instance.
- `src/links.rs` downloads a sound from a link (direct file, or a page through yt-dlp).
- `src/sources.rs` websites the Sources page searches; `src/net.rs` the HTTP layer.
- `src/updater.rs` automatic updates from GitHub releases; `src/cable.rs` the VB-Cable setup.
- `src/window.rs` the native window: dark frame, rounded corners, icon, show and hide.
