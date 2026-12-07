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

Both CLI modes:

```sh
# List every wallpaper in the library folder as "<kind>\t<absolute path>"
./target/release/rustpaper --list

# Start with a specific wallpaper (path must exist and have a supported
# extension: .png .jpg .jpeg .wgsl .mp4 .mov)
./target/release/rustpaper --wallpaper wallpapers/plasma.wgsl

# Start with the restored/default config (no arguments)
./target/release/rustpaper
```

Run with `RUST_LOG=info` to see the active wallpaper and config values.

The menu-bar tray icon provides: a list of library wallpapers (checkmark on the
active one), `Open Wallpapers Folder`, `Pause`/`Resume`, `FPS: 30`/`FPS: 60`
toggle, and `Quit`.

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

## Config

Persisted at `~/Library/Application Support/rustpaper/config.json`:

```json
{ "wallpaper": "<absolute path>", "fps": 30, "paused": false }
```

## Development

```sh
cargo test                                # unit tests (incl. WGSL validation via naga)
cargo clippy --release -- -D warnings     # lint gate
```