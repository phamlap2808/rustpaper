# rustpaper

macOS live-wallpaper app: draws animated image/shader/video content BEHIND the
desktop icons on every monitor, controlled from a menu-bar tray icon.

## Build

```sh
cargo build --release
```

The binary lands at `target/release/rustpaper`. Or simply:

```sh
cargo run --release
```

Requires Rust (edition 2021) and macOS 13+ on Apple Silicon. A logged-in GUI
session is needed for the wallpaper windows and tray icon.

## Usage

All CLI modes:

```sh
# List every wallpaper in the library folder as "<kind>\t<absolute path>"
./target/release/rustpaper --list

# Start with a specific wallpaper (path must exist and have a supported
# extension: .png .jpg .jpeg .wgsl .mp4 .mov)
./target/release/rustpaper --wallpaper wallpapers/plasma.wgsl

# Start with the restored/default config (no arguments)
./target/release/rustpaper

# Start and open the library window (egui browser) immediately
./target/release/rustpaper --ui

# Render a wallpaper and set it as the desktop (lock/login screen) picture
# on every screen, without starting the event loop. Prints one
# "screen <i>\t<png path>" line per screen.
./target/release/rustpaper --set-lockscreen wallpapers/sample.png

# Print each screen's current desktop picture as "screen <i>\t<path>"
./target/release/rustpaper --get-lockscreen
```

Run with `RUST_LOG=info` to see the active wallpaper and config values.

The menu-bar tray icon provides: a list of library wallpapers (checkmark on the
active one), `Open Wallpapers Folder`, `Open Library…`, `Set Current as Lock
Screen`, `Pause`/`Resume`, `FPS: 30`/`FPS: 60` toggle, and `Quit`.

## Library window

`rustpaper --ui` — or the tray's `Open Library…` — opens an egui library
browser (minimum 900×600, resizable):

- **Top bar** — a search box (case-insensitive file-name filter) and kind tabs
  `All` / `Image` / `Shader` / `Video`.
- **Grid** — one thumbnail card per wallpaper (file name underneath, the active
  wallpaper highlighted); the grid reflows with the window width.
- **Right panel** — details for the selected card (large preview, name, kind,
  file size, resolution when known), the **Layout** section for images/videos,
  a **Set as Lock Screen** button and a **Keep lock screen in sync** checkbox
  (every kind, shaders included), and an **Apply** button that sets it as the
  wallpaper on every screen (persisted to `config.json`, synced with the tray
  checkmark and the grid highlight).
- **Bottom bar** — `Pause`/`Resume`, an `FPS` 30/60 selector, `Open Folder`,
  `Import…` (native picker filtered to wallpaper extensions) and `Refresh`.

Files dragged onto the window are imported like `Import…`. Closing the window
only hides it — the app keeps running in the menu bar. Thumbnails are cached
under `~/Library/Application Support/rustpaper/thumbs/`, keyed by file path and
mtime.

## Adding wallpapers

Drop files into the library folder:

```
~/Library/Application Support/rustpaper/wallpapers/
```

Any file with a supported extension (`.png`, `.jpg`, `.jpeg`, `.wgsl`, `.mp4`,
`.mov`) placed there shows up in the tray menu and in `--list` output. The
folder is created on first run and seeded with the bundled samples
(`plasma.wgsl`, `waves.wgsl`, `starfield.wgsl`, `sample.png`).

Shader wallpapers must declare a uniform struct with exactly `time: f32` and
`resolution: vec2<f32>` and a `vs_main`/`fs_main` entry point pair drawing a
fullscreen triangle. Video wallpapers play looping and muted via
`AVPlayerLayer` (no wgpu surface).

## Lock / login screen picture

macOS shows the user's real desktop picture on the lock screen and at the
login window. rustpaper can set it explicitly (no admin rights needed) from
any wallpaper — the rendered picture matches the live wallpaper's framing:
images are rasterized with their current layout, shaders render one frame
offscreen, videos contribute their first frame aspect-filled.

- Library window: **Set as Lock Screen** (selected wallpaper) and **Keep lock
  screen in sync** (persisted as `"lock_sync"` in `config.json`; when on, every
  Apply also updates the lock screen).
- Tray: **Set Current as Lock Screen**.
- CLI: `--set-lockscreen <path>` / `--get-lockscreen` (see above).

Rendered pictures are cached under
`~/Library/Application Support/rustpaper/lockscreen/<screen-index>-<hash>.png`
(one fresh file per content change; older files for a screen are deleted after
a successful set). NSWorkspace errors are shown as a red label in the library
window and on stderr in CLI mode — never a crash.

## Config

Persisted at `~/Library/Application Support/rustpaper/config.json`:

```json
{
  "wallpaper": "<absolute path>",
  "fps": 30,
  "paused": false,
  "layouts": { "<absolute path>": { "mode": "fill", "align": "center", "zoom": 1.0, "bg": "#000000" } },
  "lock_sync": false
}
```

## Development

```sh
cargo test                                # unit tests (incl. WGSL validation via naga)
cargo clippy --release -- -D warnings     # lint gate
```