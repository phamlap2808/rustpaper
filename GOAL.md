# GOAL.md — `rustpaper`

Single source of truth for DEV (implements) and QA (verifies). Frozen once approved: no agent may edit it.

## 1. Objective

`rustpaper` is a macOS live-wallpaper app written in Rust (single binary crate, no bundler, no web stack) that draws animated image/shader/video content BEHIND the desktop icons on every monitor and is controlled from a menu-bar tray icon.

## 2. Constraints

- Rust stable, edition 2021, single binary crate (`cargo init --name rustpaper`). Target: macOS 13+, Apple Silicon (`aarch64-apple-darwin`).
- Allowed crates (pick the minimum that works):
  `winit`, `wgpu`, `objc2`, `objc2-foundation`, `objc2-app-kit`, `objc2-av-foundation`, `objc2-quartz-core`, `raw-window-handle`, `tray-icon`, `image`, `serde`, `serde_json`, `dirs`, `pollster`, `log`, `env_logger`, `anyhow`.
  - Justified addition: `naga` — **dev-dependency only**, used exclusively in a unit test to validate the bundled `.wgsl` shaders. Never used at runtime, never a direct dependency of the binary.
  - Any other crate must be added here with a justification before use.
- No Electron/web view, no Swift/ObjC source files (all FFI via `objc2`), no network access at runtime.
- At most 8 `.rs` files under `src/` (suggested layout: `main.rs` incl. CLI parsing, `config.rs`, `wallpaper.rs`, `window.rs`, `gpu.rs`, `video.rs`, `tray.rs`).
- No Dock icon: application activation policy is Accessory (set via `winit::platform::macos::EventLoopBuilderExtMacOS::with_activation_policy(ActivationPolicy::Accessory)` on the event loop builder, or `NSApplication::setActivationPolicy(NSApplicationActivationPolicy::Accessory)` via objc2).

## 3. Features (MVP) — exactly these, nothing more

### F1 Desktop-level window per screen
- On startup and on screen-parameter changes: one borderless (`NSWindowStyleMaskBorderless`, no titlebar) winit window per screen from `NSScreen::screens()`, each with frame exactly equal to that screen's frame.
- After window creation, reconfigure the underlying `NSWindow` via objc2:
  - `setLevel:` with `CGWindowLevelForKey(kCGDesktopWindowLevelKey)`
  - `setCollectionBehavior:` = `NSWindowCollectionBehaviorCanJoinAllSpaces | NSWindowCollectionBehaviorStationary | NSWindowCollectionBehaviorIgnoresCycle`
  - `setIgnoresMouseEvents:true`
- Result: desktop icons stay visible and clickable above the wallpaper.

### F2 Three wallpaper kinds, detected by file extension (case-insensitive)
- **image**: `.png`, `.jpg`, `.jpeg` → decoded with the `image` crate, uploaded as a wgpu texture, drawn fullscreen with aspect-fill (scale = `max(win_w/img_w, win_h/img_h)`, centered crop). Rendered ONCE (no per-frame redraw) unless the window/screen changes size.
- **shader**: `.wgsl` → fullscreen triangle/quad, fragment shader compiled by wgpu. Uniform struct contains exactly `time: f32` (seconds since start, wrapping is fine) and `resolution: vec2<f32>` (drawable size in pixels).
- **video**: `.mp4`, `.mov` → looping, MUTED playback via `AVQueuePlayer` + `AVPlayerLooper`, video drawn by an `AVPlayerLayer` added as a sublayer of the window content view's layer (native decoding; NO wgpu surface for video). `AVPlayerLayer.videoGravity = AVLayerVideoGravityResizeAspectFill`, `volume = 0`, `muted = true`.
- Kind detection is a pure function `fn kind_for_path(path: &Path) -> Option<Kind>` where `Kind ∈ {Image, Shader, Video}`; unknown extensions → `None`.
- Bundled samples in `wallpapers/` at repo root: at least 3 shaders written from scratch (`plasma.wgsl`, `waves.wgsl`, `starfield.wgsl`) plus one small `sample.png` (any generated image, ≥64×64). No video sample is bundled.

### F3 Menu-bar tray (`tray-icon`)
Menu items, in order:
1. A separator-delimited list of every file in the library folder with a supported extension, sorted by name. Each item's title = file name; the currently applied wallpaper's item shows a checkmark (`Checked` menu state). Clicking an item applies that wallpaper to all screens and rewrites the checkmark + config.
2. `Open Wallpapers Folder` → opens the library folder in Finder (`NSWorkspace.shared.openFile` or `open` via objc2).
3. `Pause` / `Resume` (label toggles) → stops/resumes shader frames and video playback.
4. `FPS: 30` / `FPS: 60` (toggles between the two, showing the current value) → caps shader frame rate.
5. `Quit` → exits the process.
Tray menu callbacks run on the main thread and mutate the same state the render loop reads.

### F4 Library + persistence
- Library folder: `~/Library/Application Support/rustpaper/wallpapers/` (via `dirs`). Created on first run; bundled samples (the 3 `.wgsl` + `sample.png`, embedded at compile time with `include_str!`/`include_bytes!` from `wallpapers/`) are copied into it once (skip files that already exist).
- Config JSON: `~/Library/Application Support/rustpaper/config.json`, schema:
  `{ "wallpaper": "<absolute path>", "fps": 30 | 60, "paused": <bool> }` (serde, exact field names).
- Defaults when file missing/invalid: `wallpaper` = `plasma.wgsl` in the library, `fps = 30`, `paused = false`.
- Config is written (atomically enough: write temp + rename, or plain write is acceptable) whenever the wallpaper, FPS or paused state changes, and restored on launch. A missing/unreadable `wallpaper` path falls back to the default without erroring.
- On startup the app logs the active wallpaper path and config values at `info` level (`log` + `env_logger`, `RUST_LOG=info`), e.g. `active wallpaper: /path/to/x.wgsl`.

### F5 Power-friendly
- Shader wallpapers: render frames capped by the FPS setting (30 or 60); no rendering when `paused == true`.
- Image wallpapers: single render, zero per-frame work.
- Video wallpapers: playback paused when `paused == true`.
- Occlusion: when a window's `NSWindow.occlusionState` does not contain the visible bit, shader rendering stops and video playback pauses for that window; resumes when it becomes visible again. (Polling `occlusionState` each frame tick, or observing `NSWindowOcclusionStateDidChangeNotification`, both satisfy this.)

### F6 Screen changes
- Observe `NSApplicationDidChangeScreenParametersNotification` (objc2 `NSNotificationCenter`). On fire: tear down and rebuild all wallpaper windows to match the current `NSScreen::screens()` list (additions, removals, frame changes).

### F7 CLI (parsed by hand from `std::env::args`; no clap)
- `rustpaper --list`: prints every file with a supported extension in the library folder, one per line, as `<kind>\t<absolute path>` where `<kind>` ∈ `image|shader|video`, sorted by path; exits 0. (Runs the first-run seeding before listing, so `--list` works on a fresh machine.)
- `rustpaper --wallpaper <path>`: starts the app with that wallpaper. The path must exist and have a supported extension; otherwise print `error: <reason>` to stderr and exit with code 2. Does not write config until the wallpaper is actually applied.
- `rustpaper` (no args): starts with the restored/default config.
- Any other unsupported extension for `--wallpaper` → stderr message + non-zero exit, app never starts.

## 4. Acceptance criteria

Each item is checkable with the commands in §6 or by reading the named file. Feature tags (F1–F7) map to §3.

1. **(build)** `cargo build --release` exits 0.
2. **(lint)** `cargo clippy --release -- -D warnings` exits 0.
3. **(F2 tests)** `cargo test` exits 0 and includes unit tests for:
   - kind detection: `.png .jpg .jpeg .wgsl .mp4 .mov` → correct kind; uppercase `.PNG`/`.WGSL` → correct kind; `.gif`, `.txt`, no-extension → `None`.
   - config JSON round-trip: serialize `Config` → JSON → deserialize → equal (field names exactly `wallpaper`, `fps`, `paused`).
   - aspect-fill math: pure function such that a 1920×1080 image in a 1000×1000 window scales by height with horizontal centering, and a 1000×1000 image in a 1920×1080 window scales by width with vertical centering.
4. **(F1)** `grep -rn "kCGDesktopWindowLevel" src/` matches; `grep -rn "CanJoinAllSpaces\|Stationary\|IgnoresCycle" src/` matches; `grep -rin "ignoresmousevents" src/` matches; `src/window.rs` contains a loop over the screen list (`NSScreen::screens` or equivalent) creating one window per screen, with each window's frame set to that screen's frame.
5. **(F2 shaders)** `ls wallpapers/*.wgsl | wc -l` ≥ 3; `cargo test` includes a test that finds every `wallpapers/*.wgsl`, parses each with the naga WGSL frontend, and asserts zero errors (naga is the dev-dependency; QA runs this as part of `cargo test`).
6. **(F2 video)** `grep -rn "AVQueuePlayer\|AVPlayerLooper" src/` matches; `src/video.rs` sets the player muted (`setMuted:true` or `volume = 0`) and the layer to aspect-fill; video path creates no wgpu surface (read `src/video.rs` to confirm).
7. **(F3)** `src/tray.rs` builds a menu containing: one item per library wallpaper (title = file name, `Checked` state on the active one), `Open Wallpapers Folder`, a Pause/Resume toggle, an FPS 30/60 toggle, and `Quit`. Verify by reading `src/tray.rs`; `grep -rn "Open Wallpapers Folder\|Quit" src/` matches.
8. **(F6)** `grep -rn "DidChangeScreenParameters" src/` matches, and the handler tears down + rebuilds windows from the current screen list (read the handler).
9. **(F5)** Source shows: shader frame pacing capped by the configured FPS; render/playback skipped while `paused`; `grep -rn "occlusionState\|OcclusionState" src/` matches and the occluded check gates shader rendering and video playback (read the code).
10. **(F7 list)** After seeding, `./target/release/rustpaper --list` exits 0; every stdout line matches `^(image|shader|video)\t/` (tab-separated absolute path); at least one `shader\t` line exists.
11. **(F7 bad extension)** `./target/release/rustpaper --wallpaper /tmp/nonexistent.xyzzy; echo $?` → stderr contains `error:`, exit code is exactly 2.
12. **(F7 missing file)** `./target/release/rustpaper --wallpaper /tmp/does_not_exist.wgsl; echo $?` → stderr contains `error:`, exit code is exactly 2.
13. **(F4 seeding)** After any CLI invocation, `$HOME/Library/Application Support/rustpaper/wallpapers/` exists and contains ≥4 files including `plasma.wgsl`, `waves.wgsl`, `starfield.wgsl`, `sample.png`.
14. **(F5 smoke — shader)** `./target/release/rustpaper --wallpaper wallpapers/plasma.wgsl &` stays alive ≥10 s (`kill -0 $PID` succeeds); average of 5 `ps -p $PID -o %cpu=` samples (2 s apart) < 25 at the default 30 FPS. (Requires a logged-in GUI session.)
15. **(F2 smoke — image)** Same procedure with `./target/release/rustpaper --wallpaper wallpapers/sample.png`: stays alive ≥10 s (CPU check optional — it renders once).
16. **(F2 smoke — video)** QA generates `/tmp/rp_test.mp4` with `ffmpeg -y -f lavfi -i testsrc=size=640x360:rate=30 -t 3 /tmp/rp_test.mp4`, runs `./target/release/rustpaper --wallpaper /tmp/rp_test.mp4 &`, process alive ≥10 s. SKIP with note if `ffmpeg` is not installed.
17. **(F4 persistence)** After `rm -f config.json`, running `--wallpaper <repo>/wallpapers/plasma.wgsl` for ≥3 s then killing it leaves `config.json` with `"wallpaper"` ending in `plasma.wgsl`, `"fps"` 30, `"paused"` false. Relaunching with no args stays alive ≥3 s and its `RUST_LOG=info` stderr shows the plasma wallpaper was restored (`grep -i plasma` on the log).
18. **(constraint)** `grep -rn "Accessory" src/` matches (no Dock icon).
19. **(constraint)** `grep -rn "unwrap()\|expect(" src/` — every match is either inside a `#[cfg(test)]` block or carries a `// SAFE:` justification comment on the same line or the line above; QA reads each match.
20. **(constraint)** `find src -name '*.rs' | wc -l` ≤ 8.
21. **(constraint)** `README.md` exists at repo root with build instructions (`cargo build --release` / `cargo run`), both CLI modes, and a section on adding wallpapers (drop files into the library folder). Verified by reading it.
22. **(constraint)** `Cargo.toml` dependencies are a subset of §2's allowed list, plus `naga` under `[dev-dependencies]` only.

## 5. Non-goals

No workshop/online store, no audio, no interactive/mouse-reactive wallpapers, no web wallpapers, no per-monitor different wallpapers, no auto-start login item, no code signing/notarization, no .app bundling, no settings GUI beyond the tray menu.

## 6. Verification commands

QA runs these from the repo root, in order. AC numbers in comments map to §4.

```sh
# --- static (AC1-5, 18-22) ---
cargo build --release                                   # AC1: exit 0
cargo clippy --release -- -D warnings                   # AC2: exit 0
cargo test                                              # AC3, AC5: exit 0
ls wallpapers/*.wgsl | wc -l                            # AC5: >= 3
find src -name '*.rs' | wc -l                           # AC20: <= 8
grep -rn "kCGDesktopWindowLevel" src/                   # AC4
grep -rn "CanJoinAllSpaces\|Stationary\|IgnoresCycle" src/  # AC4
grep -rin "ignoresmousevents" src/                      # AC4
grep -rn "AVQueuePlayer\|AVPlayerLooper" src/           # AC6
grep -rn "Open Wallpapers Folder\|Quit" src/            # AC7
grep -rn "DidChangeScreenParameters" src/               # AC8
grep -rn "occlusionState\|OcclusionState" src/          # AC9
grep -rn "Accessory" src/                               # AC18
grep -rn "unwrap()\|expect(" src/                       # AC19: inspect every hit
cat Cargo.toml                                          # AC22
# AC7 (menu items), AC9 (paused/FPS gating), AC21 (README): read src/tray.rs, src/, README.md

# --- CLI (also performs first-run seeding, AC13) ---
./target/release/rustpaper --list                       # AC10: exit 0, kind<TAB>abs-path lines
ls "$HOME/Library/Application Support/rustpaper/wallpapers"   # AC13: >= 4 files
./target/release/rustpaper --wallpaper /tmp/nonexistent.xyzzy; echo "exit=$?"   # AC11: exit=2, stderr error:
./target/release/rustpaper --wallpaper /tmp/does_not_exist.wgsl; echo "exit=$?" # AC12: exit=2, stderr error:

# --- runtime smoke: shader (AC14) ---
./target/release/rustpaper --wallpaper wallpapers/plasma.wgsl 2>/tmp/rp_sh.log &
PID=$!
sleep 10
kill -0 $PID && echo SHADER_ALIVE                       # must print SHADER_ALIVE
for i in 1 2 3 4 5; do ps -p $PID -o %cpu=; sleep 2; done | awk '{s+=$1; n++} END {printf "SHADER_AVG_CPU=%.1f\n", s/n}'   # < 25
kill $PID; wait $PID 2>/dev/null

# --- runtime smoke: image (AC15) ---
./target/release/rustpaper --wallpaper wallpapers/sample.png 2>/dev/null &
PID=$!
sleep 10
kill -0 $PID && echo IMAGE_ALIVE                        # must print IMAGE_ALIVE
kill $PID; wait $PID 2>/dev/null

# --- runtime smoke: video (AC16; SKIP if no ffmpeg) ---
if command -v ffmpeg >/dev/null 2>&1; then
  ffmpeg -y -loglevel error -f lavfi -i testsrc=size=640x360:rate=30 -t 3 /tmp/rp_test.mp4
  ./target/release/rustpaper --wallpaper /tmp/rp_test.mp4 2>/dev/null &
  PID=$!
  sleep 10
  kill -0 $PID && echo VIDEO_ALIVE                      # must print VIDEO_ALIVE
  kill $PID; wait $PID 2>/dev/null
else
  echo "VIDEO_SMOKE_SKIPPED: ffmpeg not installed"
fi

# --- config persistence (AC17) ---
CFG="$HOME/Library/Application Support/rustpaper/config.json"
rm -f "$CFG"
./target/release/rustpaper --wallpaper "$PWD/wallpapers/plasma.wgsl" 2>/dev/null &
PID=$!; sleep 4; kill $PID; wait $PID 2>/dev/null
cat "$CFG"                                              # wallpaper ends with plasma.wgsl, fps 30, paused false
RUST_LOG=info ./target/release/rustpaper 2>/tmp/rp_restore.log &   # relaunch, no args
PID=$!; sleep 5; kill -0 $PID && echo RESTORE_ALIVE
grep -i "plasma" /tmp/rp_restore.log                    # restored wallpaper logged
kill $PID; wait $PID 2>/dev/null

# --- cleanup ---
pkill -f 'target/release/rustpaper' 2>/dev/null; true
```

## 7. Risks / notes for DEV

- **Threads**: ALL AppKit/objc2 calls (window creation/reconfiguration, NSWorkspace, NSNotificationCenter observers, tray menu callbacks, AVPlayerLayer mutations) must happen on the main thread. Run the winit event loop on the main thread; drive rendering from winit's `AboutToWait`/request-redraw or a main-thread timer — do NOT spawn threads that touch AppKit objects. `AVQueuePlayer` has its own internal playback thread; that is fine, but only touch it from the main thread.
- **winit → NSWindow**: winit's `Window` exposes the `NSView`/`NSWindow` via `raw_window_handle` (`HasWindowHandle`); `objc2::rc::Id`/msg-send the `NSWindow` from the view's `window` property or cast the window handle's `raw` pointer. Reconfigure level/collectionBehavior/ignoresMouseEvents AFTER the window is created (winit has no API for desktop-level windows). Set `NSWindow.setReleasedWhenClosed(false)` to avoid crashes on teardown.
- **wgpu surface**: create the surface from the winit window (wgpu's winit support / raw handle). The `NSView` must be layer-backed for the video path: ensure `view.setWantsLayer(true)` and add the `AVPlayerLayer` as a sublayer of `view.layer`. For video wallpapers do NOT create a wgpu surface at all.
- **Winit window flags**: `Window::default_attributes().with_decorations(false).with_resizable(false).with_visible(true)` plus position/size from the screen frame. If a titlebar remnant remains, call `setStyleMask:` with `NSWindowStyleMask::Borderless` via objc2.
- **CGWindowLevelForKey**: lives in CoreGraphics and `objc2-core-graphics` is NOT allowed. Declare it yourself: `#[link(name = "CoreGraphics", kind = "framework")] extern "C" { fn CGWindowLevelForKey(key: i32) -> i32; }` with `const kCGDesktopWindowLevelKey: i32 = 2;` (keep that exact constant name so AC4 grep matches).
- **Occlusion bit**: `NSWindowOcclusionState::NSWindowOcclusionStateVisible` is a bitflag; test with `&`.
- **`%cpu` note**: `ps -o %cpu=` is a lifetime average including startup; if the smoke CPU number is marginal, verify the frame cap is actually engaged (log or `log::debug` frame pacing) before optimizing.
- **GUI session required**: smokes (AC14–17) need a logged-in macOS session; windows render at desktop level behind icons — this is expected, they will not appear in front.
- **naga version**: use the `naga` dev-dependency version compatible with the `wgpu` version chosen; test parses WGSL text, no GPU device needed.