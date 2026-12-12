# GOAL.md — `rustpaper`

Single source of truth for DEV (implements) and QA (verifies). Frozen once approved: no agent may edit it.

## 1. Objective

`rustpaper` is a macOS live-wallpaper app written in Rust (single binary crate, no bundler, no web stack) that draws animated image/shader/video content BEHIND the desktop icons on every monitor and is controlled from a menu-bar tray icon and an egui library window.

## 2. Constraints

- Rust stable, edition 2021, single binary crate (`cargo init --name rustpaper`). Target: macOS 13+, Apple Silicon (`aarch64-apple-darwin`).
- Allowed crates (pick the minimum that works):
  `winit`, `wgpu`, `objc2`, `objc2-foundation`, `objc2-app-kit`, `objc2-av-foundation`, `objc2-quartz-core`, `raw-window-handle`, `tray-icon`, `image`, `serde`, `serde_json`, `dirs`, `pollster`, `log`, `env_logger`, `anyhow`.
  - **v2 additions**: `egui`, `egui-winit`, `egui-wgpu`, optionally `rfd` (native file picker). Justified: `objc2-core-media` (CMTime for `AVAssetImageGenerator`) and `objc2-core-graphics` (read the returned `CGImage` pixels via a CGBitmapContext so the `image` crate can save the PNG) — use the 0.3.x line matching the existing objc2-* crates. All other additions must be justified here with a one-line rationale before use.
  - Justified addition: `naga` — **dev-dependency only**, used exclusively in a unit test to validate the bundled `.wgsl` shaders. Never used at runtime, never a direct dependency of the binary.
  - Any other crate must be added here with a justification before use.
  - **v3**: zero new crates. Layout controls use only existing dependencies (egui's built-in color picker / slider / grid widgets). The `src/` file cap stays at 12 (AC37); prefer extending existing modules over adding new files.
  - **v4**: zero new crates unless justified here with a one-line rationale. The lock-screen APIs (`NSWorkspace setDesktopImageURL:forScreen:options:error:` / `desktopImageURLForScreen:`) live in `objc2-app-kit` (already allowed) — enable its `NSWorkspace` feature if not already enabled (feature unification via winit/tray-icon may already provide it; `cargo build` will tell). No new `src/` `.rs` files unless the 12-file cap (AC37) forces it.
- No Electron/web view, no Swift/ObjC source files (all FFI via `objc2`), no network access at runtime. **No eframe** (it would own a second event loop), no Swift UI.
- At most 12 `.rs` files under `src/` (v2 raised from 8; suggested layout: `main.rs` incl. CLI parsing, `config.rs`, `wallpaper.rs`, `window.rs`, `gpu.rs`, `video.rs`, `tray.rs`, `ui.rs`, `thumbnails.rs`, `import.rs`, `live_sync.rs`).
- No Dock icon: application activation policy is Accessory (set via `winit::platform::macos::EventLoopBuilderExtMacOS::with_activation_policy(ActivationPolicy::Accessory)` on the event loop builder, or `NSApplication::setActivationPolicy(NSApplicationActivationPolicy::Accessory)` via objc2). **v2 decision**: while the library window is visible the app switches to `Regular` (Dock icon visible) and back to `Accessory` when it is hidden; at launch without `--ui` it is Accessory (no Dock icon). Checked by grep (AC43) and MANUAL (AC40).

## 3. Features (MVP) — exactly these, nothing more

### F1 Desktop-level window per screen
- On startup and on screen-parameter changes: one borderless (`NSWindowStyleMaskBorderless`, no titlebar) winit window per screen from `NSScreen::screens()`, each with frame exactly equal to that screen's frame.
- After window creation, reconfigure the underlying `NSWindow` via objc2:
  - `setLevel:` with `CGWindowLevelForKey(kCGDesktopWindowLevelKey)`
  - `setCollectionBehavior:` = `NSWindowCollectionBehaviorCanJoinAllSpaces | NSWindowCollectionBehaviorStationary | NSWindowCollectionBehaviorIgnoresCycle`
  - `setIgnoresMouseEvents:true`
- Result: desktop icons stay visible and clickable above the wallpaper.

### F2 Three wallpaper kinds, detected by file extension (case-insensitive)
- **image**: `.png`, `.jpg`, `.jpeg` → decoded with the `image` crate, uploaded as a wgpu texture, drawn fullscreen with aspect-fill (scale = `max(win_w/img_w, win_h/img_h)`, centered crop). Rendered ONCE (no per-frame redraw) unless the window/screen changes size. (v3 note: aspect-fill is now the default `fill` layout mode; the draw can be reframed by the per-wallpaper layout — F13 — still without re-decoding.)
- **shader**: `.wgsl` → fullscreen triangle/quad, fragment shader compiled by wgpu. Uniform struct contains exactly `time: f32` (seconds since start, wrapping is fine) and `resolution: vec2<f32>` (drawable size in pixels).
- **video**: `.mp4`, `.mov` → looping, MUTED playback via `AVQueuePlayer` + `AVPlayerLooper`, video drawn by an `AVPlayerLayer` added as a sublayer of the window content view's layer (native decoding; NO wgpu surface for video). `AVPlayerLayer.videoGravity = AVLayerVideoGravityResizeAspectFill`, `volume = 0`, `muted = true`. (v3 note: the gravity now follows the wallpaper's layout mode — fill/fit/stretch map to ResizeAspectFill/ResizeAspect/Resize; default stays ResizeAspectFill. See F13/AC48.)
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
- **v4 addition**: a `Set Current as Lock Screen` item after `Open Library…` (F15). The rest of the menu is unchanged.

### F4 Library + persistence
- Library folder: `~/Library/Application Support/rustpaper/wallpapers/` (via `dirs`). Created on first run; bundled samples (the 3 `.wgsl` + `sample.png`, embedded at compile time with `include_str!`/`include_bytes!` from `wallpapers/`) are copied into it once (skip files that already exist).
- Config JSON: `~/Library/Application Support/rustpaper/config.json`, schema:
  `{ "wallpaper": "<absolute path>", "fps": 30 | 60, "paused": <bool> }` (serde, exact field names; v3 adds the top-level `layouts` map — F13; v4 adds `"lock_sync": <bool>`, default `false` — F15/AC58).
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
- **v2 addition**: `rustpaper --ui`: starts the app and immediately opens the library window (in addition to the tray).
- **v4 additions**: `rustpaper --set-lockscreen <path>` (render + set the desktop picture on every screen) and `rustpaper --get-lockscreen` (print each screen's current desktop picture) — full spec in F15. Same missing-file / unsupported-extension error rules as `--wallpaper` (stderr `error:` + exit 2).

### F8 Library window (egui)
A resizable egui window titled **"rustpaper"** (minimum size 900×600) that shows the wallpaper library and controls.

- Opened from:
  - Tray menu item **"Open Library…"** (new item in the tray menu, after "Open Wallpapers Folder").
  - CLI flag `--ui` at launch.
- Closing the window hides it (does NOT terminate the app); the app keeps running in the tray.
- When the library window is visible, the app switches to `NSApplicationActivationPolicyRegular` (Dock icon appears); when hidden, back to `Accessory`. This is checked by QA with `grep` or runtime assertion.
- Integrated into the **existing winit event loop** via `egui-winit` + `egui-wgpu`. No eframe (it would own a second event loop). Same process, same loop, one more winit window.
- Rendering: egui repaints on demand only (on input, or when egui asks via `request_repaint` / `repaint_delay`, e.g. while thumbnails are still loading) — NOT every frame — so an idle open window costs little CPU (AC36). It never blocks the main event loop or wallpaper rendering.

### F9 Library window layout
Top bar, center grid, right panel, bottom bar:

- **Top bar**:
  - Search box: filters the grid by file name (case-insensitive substring match).
  - Kind filter tabs: `All / Image / Shader / Video` (radio-style buttons; default `All`). Selecting a tab filters the grid to that kind.
- **Center grid**: thumbnail cards (see F10). Each card shows:
  - Thumbnail (image/shader/video preview, or placeholder).
  - File name underneath.
  - The active wallpaper card is visually highlighted (e.g., border or background tint).
  - Grid reflows with window width (responsive layout).
- **Right panel** (when a card is selected):
  - Large preview of the selected wallpaper.
  - Metadata: file name, kind, file size, resolution (when known for image/video).
  - **Apply** button: applies the selected wallpaper to all screens (same as clicking it in the tray), persists to `config.json`, and updates the tray checkmark + the grid highlight within one frame.
  - **v4 addition**: for every kind (shaders included), a **"Set as Lock Screen"** button and a **"Keep lock screen in sync"** checkbox between the metadata / Layout section and the Apply button (F15).
- **Bottom bar**:
  - Pause/Resume toggle (same state as the tray item).
  - FPS 30/60 selector (same state as the tray item).
  - "Open Folder" button (opens the library folder in Finder, same as the tray item).
  - "Import…" button (opens a native file picker; see F11).

### F10 Thumbnails
Each wallpaper gets a thumbnail for the grid. Generated off the UI thread where possible and cached at `~/Library/Application Support/rustpaper/thumbs/` (keyed by path + mtime).

- **Image**: downscaled image (≤300 px wide, aspect preserved).
- **Shader**: one frame rendered offscreen (time = 1.0) using the existing shader pipeline.
- **Video**: first frame extracted via `AVAssetImageGenerator` (AVFoundation).
- Broken or unsupported file → placeholder card (e.g., a generic icon or solid color), never a crash.

### F11 Import
"Import…" button in the library window's bottom bar opens a native file picker filtered to supported extensions (`.png`, `.jpg`, `.jpeg`, `.wgsl`, `.mp4`, `.mov`).

- Implementation: `rfd` crate (native file picker via `objc2`), or a hand-rolled `NSOpenPanel` via objc2.
- The selected file is copied into the library folder and appears in the grid without restarting the app.
- Dropping a file onto the library window does the same as "Import…" (drag-and-drop handling via winit's `WindowEvent::HoveredFile` or `DroppedFile`).

### F12 Live sync (tray ↔ window)
The tray menu and the library window stay consistent:

- Applying a wallpaper from either the tray or the window's "Apply" button updates the checkmark/highlight in the other within one frame.
- A file added to the library folder by Finder appears in the grid after the user clicks a **"Refresh"** button (no file watcher needed; the button re-reads the library folder).
- Pause/FPS state changes from either UI (tray or window) are reflected in the other immediately.

### F13 Layout per wallpaper (v3)
Every wallpaper has a persisted layout: scale **mode**, **alignment**, **zoom**, and **background color**.

- **Scale mode** (serde string values `fill | fit | stretch | center | tile`):
  - `fill` — aspect-fill (cover), current v1/v2 behavior. **Default.**
  - `fit` — aspect-fit (contain): the whole image is visible, letterbox/pillarbox bars filled with the background color.
  - `stretch` — ignore aspect ratio; image fills the window exactly.
  - `center` — 1:1 pixels, no scaling; image cropped if larger than the window, padded with the background color if smaller.
  - `tile` — image repeated at 1:1 pixels to fill the window.
- **Alignment** (serde string `top_left | top | top_right | left | center | right | bottom_left | bottom | bottom_right`; a 3×3 anchor): used by `fill`, `fit`, `center`. Default `center`. Ignored by `stretch`/`tile`.
- **Zoom**: 100–300 % (stored as a f32 multiplier `1.0`–`3.0`, default `1.0`), applied AFTER the scale mode; only meaningful for `fill`/`fit`/`center` (ignored by `stretch`/`tile`).
- **Background color** for letterbox/padding areas: default black (`#000000`), stored as a `"#rrggbb"` string, chosen in the UI with a color picker.
- Kind coverage:
  - **image**: all controls apply (mode, alignment, zoom, bg).
  - **video**: only `fill` / `fit` / `stretch` are honored, mapped to `AVLayerVideoGravityResizeAspectFill` / `AVLayerVideoGravityResizeAspect` / `AVLayerVideoGravityResize`. Alignment/zoom/bg are ignored, and their controls are DISABLED in the UI for video (only the mode selector is enabled).
  - **shader**: no layout controls at all (shaders always render fullscreen); the UI shows no Layout section for shaders.
- **Persistence**: stored per wallpaper path in `config.json` under a top-level `layouts` map:
  `"layouts": { "<absolute path>": { "mode": "fit", "align": "center", "zoom": 1.0, "bg": "#000000" } }`.
  A missing entry means defaults (`fill`/`center`/`1.0`/`#000000`). A config.json WITHOUT the `layouts` key (written by v2) must still load (serde `#[serde(default)]`); likewise an entry with missing/invalid fields falls back to defaults rather than erroring.

### F14 Layout UI (v3)
In the library window's **right panel**, under the metadata (above the Apply button), a **"Layout"** section for the selected wallpaper:

- **Mode selector**: `Fill / Fit / Stretch / Center / Tile` for images; only `Fill / Fit / Stretch` for videos (others disabled/hidden).
- **3×3 alignment grid**: nine clickable anchor buttons (top-left … center … bottom-right); shows the current alignment; disabled for videos.
- **Zoom slider**: 100–300 %, shows the current value; disabled for videos.
- **Color picker**: egui's built-in color widget for the background color; disabled for videos.
- **"Reset" button**: restores this wallpaper's layout to the defaults (`fill`/`center`/`100%`/`#000000`).
- Changes apply **LIVE** when the selected wallpaper is the active one: the wallpaper updates within one frame with NO re-decode of the image (only the UV uniforms / video gravity change), and every change persists to `config.json` immediately.
- Layout controls are NOT in the tray menu (tray is unchanged from v2).

### F15 Lock / login screen picture (v4)

macOS 14+ shows the user's real desktop picture on the lock screen and at the login window (after logout / fast user switching). rustpaper draws its own desktop-level windows (F1), so the real picture is never changed by the live wallpaper — F15 sets it explicitly via `NSWorkspace` (no admin rights needed).

- **Library window (right panel)** — for the selected wallpaper, every kind including shaders (unlike the Layout section, which shaders hide):
  - Button **"Set as Lock Screen"**: renders + sets the desktop picture on every screen from the selected wallpaper (same rendering rules as `--set-lockscreen` below).
  - Checkbox **"Keep lock screen in sync"**, persisted in config.json as `"lock_sync": bool` (default `false`). When on, every wallpaper Apply also updates the lock screen.
- **Tray menu**: item **"Set Current as Lock Screen"** (after "Open Library…") — sets the currently applied wallpaper as the desktop picture on every screen.
- **What gets set, per kind** — rendered per screen at that screen's pixel size (`NSScreen.frame` × `backingScaleFactor`):
  - **image**: a PNG rendered with the wallpaper's current layout (F13: mode / align / zoom / bg) applied, so the lock screen looks like the live wallpaper, not just the raw file.
  - **shader**: one frame rendered offscreen at the screen's pixel size (time = 1.0).
  - **video**: the first frame via `AVAssetImageGenerator`, aspect-fill to the screen size.
- **Rendered files**: `~/Library/Application Support/rustpaper/lockscreen/<screen-index>-<hash>.png`, where `<hash>` derives from the rendered content so the file name changes whenever the content changes (macOS caches desktop pictures by URL — a reused path would not refresh). After a successful set for a screen, older `lockscreen/<screen-index>-*.png` files are deleted; files belonging to other screens are kept.
- **CLI `--set-lockscreen <path>`**: renders + sets for all screens without starting the event loop (like `--list`); prints one line per screen `screen <i>\t<png path>` to stdout; exits 0. Unsupported extension or missing file → `error: <reason>` on stderr + exit 2 (same rules as `--wallpaper`); a failing invocation must not change any screen's picture.
- **CLI `--get-lockscreen`**: prints the current desktop picture URL of each screen (`NSWorkspace desktopImageURLForScreen`) as `screen <i>\t<path>`; exits 0. QA uses it to save, verify and restore the user's picture (§6 v4 block).
- **Errors**: NSWorkspace errors are shown in the library window as a red label and on stderr in CLI mode — never a crash.

## 4. Acceptance criteria

Each item is checkable with the commands in §6 or by reading the named file. Feature tags (F1–F7) map to §3.

1. **(build)** `cargo build --release` exits 0.
2. **(lint)** `cargo clippy --release -- -D warnings` exits 0.
3. **(F2 tests)** `cargo test` exits 0 and includes unit tests for:
   - kind detection: `.png .jpg .jpeg .wgsl .mp4 .mov` → correct kind; uppercase `.PNG`/`.WGSL` → correct kind; `.gif`, `.txt`, no-extension → `None`.
   - config JSON round-trip: serialize `Config` → JSON → deserialize → equal (field names exactly `wallpaper`, `fps`, `paused`).
   - aspect-fill math: pure function such that a 1920×1080 image in a 1000×1000 window scales by height with horizontal centering, and a 1000×1000 image in a 1920×1080 window scales by width with vertical centering. (v3 note: this behavior is now expressed by `layout_uv` with `mode=fill, align=center` — the assertions must still pass, possibly inside a `layout_fill_*` test instead of an `aspect_fill_*` test; see AC46f.)
4. **(F1)** `grep -rn "kCGDesktopWindowLevel" src/` matches; `grep -rn "CanJoinAllSpaces\|Stationary\|IgnoresCycle" src/` matches; `grep -rin "ignoresMouseEvents" src/` matches (v2 typo fix: was `ignoresmousevents`; `-i` kept); `src/window.rs` contains a loop over the screen list (`NSScreen::screens` or equivalent) creating one window per screen, with each window's frame set to that screen's frame.
5. **(F2 shaders)** `ls wallpapers/*.wgsl | wc -l` ≥ 3; `cargo test` includes a test that finds every `wallpapers/*.wgsl`, parses each with the naga WGSL frontend, and asserts zero errors (naga is the dev-dependency; QA runs this as part of `cargo test`).
6. **(F2 video)** `grep -rn "AVQueuePlayer\|AVPlayerLooper" src/` matches; `src/video.rs` sets the player muted (`setMuted:true` or `volume = 0`) and the layer to aspect-fill; video path creates no wgpu surface (read `src/video.rs` to confirm). (v3 note: the gravity is now chosen from the per-wallpaper layout mode; the default `fill` still sets aspect-fill, so this criterion holds by default — see AC49.)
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
20. **(constraint)** `find src -name '*.rs' | wc -l` ≤ 8. (v2/v3 note: superseded by AC37 — the effective cap is 12; v2 raised it. Judge this criterion as ≤ 12.)
21. **(constraint)** `README.md` exists at repo root with build instructions (`cargo build --release` / `cargo run`), both CLI modes, and a section on adding wallpapers (drop files into the library folder). Verified by reading it.
22. **(constraint)** `Cargo.toml` dependencies are a subset of §2's allowed list, plus `naga` under `[dev-dependencies]` only.

### v2 acceptance criteria (new for library window)

23. **(v2 build)** After adding `egui`, `egui-winit`, `egui-wgpu` (and optionally `rfd`), `cargo build --release` exits 0.
24. **(v2 lint)** `cargo clippy --release -- -D warnings` exits 0.
25. **(v2 single wgpu)** Exactly one wgpu version in the graph (v2 downgrades `wgpu 31` → `wgpu 30` to match `egui-wgpu 0.38`): `grep -c '^name = "wgpu"$' Cargo.lock` prints `1`, and `cargo tree -i wgpu --depth 0` exits 0 and prints a line starting with `wgpu v30.` (it errors if two versions exist).
26. **(v2 --ui flag)** `./target/release/rustpaper --ui &` stays alive ≥10 s (`kill -0 $PID` succeeds); a window owned by rustpaper with a normal (layer 0) level and size ≥900×600 exists. QA check: `swift scripts/windows.swift` (script uses `CGWindowListCopyWindowInfo` to list windows and filter for rustpaper-owned windows with layer 0 and width ≥900, height ≥600; prints `LIBRARY_WINDOW_FOUND` if found).
27. **(v2 tray menu "Open Library…")** `grep -rn "Open Library" src/` matches; the tray menu builder includes a menu item with that exact label (read `src/tray.rs`).
28. **(v2 search filter)** `grep -rn "search\|filter" src/` (or equivalent) matches; source shows a text input that filters the grid by file name (case-insensitive).
29. **(v2 kind tabs)** `grep -rn "\"All\"\|\"Image\"\|\"Shader\"\|\"Video\"" src/` matches; source shows radio-style tabs or buttons that filter by kind.
30. **(v2 Apply button)** `grep -rn "Apply" src/` matches; source shows a button labeled "Apply" that applies the selected wallpaper and persists config.
31. **(v2 Import)** `grep -rn "Import\|rfd\|NSOpenPanel" src/` matches; source shows a file picker (either `rfd::FileDialog` or objc2 `NSOpenPanel`) filtered to supported extensions; the selected file is copied to the library folder.
32. **(v2 Refresh)** `grep -rn "Refresh" src/` matches; source shows a "Refresh" button that re-reads the library folder.
33. **(v2 drag-drop)** `grep -rn "DroppedFile\|HoveredFile" src/` matches; source shows winit event handling for dropped files (the file is imported like the "Import…" button).
34. **(v2 AVAssetImageGenerator)** `grep -rn "AVAssetImageGenerator" src/` matches; source shows this class used to extract the first frame from a video for its thumbnail.
35. **(v2 thumbnail cache)** After launching `./target/release/rustpaper --ui &` for ≥10 s, files exist in `$HOME/Library/Application Support/rustpaper/thumbs/` for every wallpaper in the library folder (count matches the number of files in `$HOME/Library/Application Support/rustpaper/wallpapers/` with supported extensions).
36. **(v2 idle CPU)** With the library window open and idle (no interaction), average of 5 `ps -p $PID -o %cpu=` samples (2 s apart) < 15%.
37. **(v2 file count)** `find src -name '*.rs' | wc -l` ≤ 12.
38. **(v2 wgpu downgrade)** `grep -E '^wgpu = .*"30' Cargo.toml` matches; `grep -A1 '^name = "wgpu"$' Cargo.lock` shows `version = "30.`; the `naga` dev-dependency is `30.x` (`grep -E '^naga = .*"30' Cargo.toml`).
39. **(v2 unit tests)** `cargo test` exits 0 and includes unit tests for:
   - search/filter logic: pure function that filters a list of `(kind, path)` pairs by search substring and kind.
   - thumbnail cache key: pure function that generates a cache filename from `(path, mtime)`.
   - import copying: function that copies a file into a temp directory and verifies it exists at the destination.

43. **(v2 Dock policy)** `grep -rn "Regular" src/` and `grep -rn "Accessory" src/` both match; source shows Regular set when the library window is shown and Accessory when it is hidden.

### v2 MANUAL criteria (require human interaction; QA marks SKIP-MANUAL, not PASS)

40. **(MANUAL)** Open the library window (via tray "Open Library…" or `--ui`). Verify:
   - Window appears, titled "rustpaper", resizable, min 900×600.
   - Dock icon appears when the window is open, disappears when closed.
   - Closing the window does NOT quit the app (tray icon remains).
   - Grid shows all library wallpapers with thumbnails; active wallpaper is highlighted.
   - Search box filters by name (type "plasma" → only plasma shows).
   - Kind tabs filter (click "Shader" → only shaders show).
   - Click a card → right panel shows preview + metadata + Apply button.
   - Click Apply → wallpaper applies, tray checkmark updates, card highlight moves.
   - Bottom bar: Pause/Resume toggles state, FPS selector changes FPS, "Open Folder" opens Finder, "Import…" opens file picker.
   - Drag a `.png` onto the window → it is imported and appears in the grid.
   - Click "Refresh" → newly added files (via Finder) appear.
41. **(MANUAL)** Thumbnails look correct: images are downscaled, shaders show one frame, videos show the first frame.
42. **(MANUAL)** Tray ↔ window sync: apply from tray → card highlight updates in the window; apply from window → tray checkmark updates.

### v3 acceptance criteria (new: layout per wallpaper)

44. **(v3 regression)** QA re-runs the FULL v1 verification block and the FULL v2 verification block from §6. Every automated criterion that passed before (AC1–AC39, AC43) must still pass. AC40–42 and AC54–56 remain SKIP-MANUAL.
45. **(F13 layout_uv)** `grep -rn "fn layout_uv" src/` matches. The function lives in `src/wallpaper.rs`, is a pure function (read it: no filesystem, network, GPU or AppKit calls) taking mode, alignment, zoom, image w/h and window w/h and returning `(uv_scale, uv_offset)` in the same screen-UV convention `create_image_bind_group` already uses; `grep -rn "layout_uv" src/gpu.rs` matches (the image bind-group path calls it instead of computing fill math inline).
46. **(F13 unit tests)** `cargo test layout_` exits 0, and `grep -rn "fn layout_" src/ | wc -l` ≥ 7. The coverage list below is the binding check (QA reads the test bodies); the count is only a sanity floor — folding the alignment/zoom assertions into the mode tests is acceptable, so a compliant implementation may have as few as 7 `layout_*` tests. Test names start with `layout_` so QA can grep them:
   a. fill+center reproduces the AC3 aspect-fill assertions (1920×1080 image in 1000×1000 window → height-driven scale, horizontal centering; 1000×1000 image in 1920×1080 → width-driven, vertical centering).
   b. fit: 1920×1080 image in a 1000×1000 window → whole image visible (scale = min-ratio), letterbox bars, offset per alignment.
   c. stretch: UVs map the whole window onto the whole image regardless of aspect ratio.
   d. center: 1:1 pixels — a small image is not scaled up (padding case) and a large image is cropped, per alignment.
   e. tile: the resulting UV scale is > 1 (e.g. a 100×100 image in a 1000×1000 window repeats 10×10).
   f. non-center alignment asserted for fill, fit and center (one test per mode, or one combined test is fine).
   g. zoom: zoom 2.0 vs 1.0 changes the UVs as expected for fill (more crop at 200 %).
   h. config backward-compat: a v2-era JSON string `{"wallpaper": "...", "fps": 30, "paused": false}` (no `layouts` key) deserializes without error; layouts default to empty; a missing entry yields fill/center/1.0/#000000.
   i. config round-trip with layouts: serialize → JSON contains `layouts`, `mode`, `align`, `zoom`, `bg` → deserialize → equal.
47. **(F13/F14 mode evidence)** Each serde mode string appears in src — `for m in fill fit stretch center tile; do grep -rq "\"$m\"" src/ || echo "MISSING $m"; done` prints nothing — and QA reads the scale-mode enum (in `src/wallpaper.rs` or `src/config.rs`) to confirm all five strings (`fill`, `fit`, `stretch`, `center`, `tile`) are its serde representations (the `"center"` grep alone could be satisfied by the align enum, so the enum read is the real check). Each capitalized UI label appears in `src/ui.rs`: `for w in Fill Fit Stretch Center Tile; do grep -rq "$w" src/ui.rs || echo "MISSING $w"; done` prints nothing. QA reads `src/ui.rs` to confirm the mode selector offers these five for images.
48. **(F13 video gravity)** `grep -rnE "AVLayerVideoGravityResizeAspect([^F]|$)" src/` matches (Fit) and `grep -rnE "AVLayerVideoGravityResize([^A]|$)" src/` matches (Stretch); reading `src/video.rs`, the gravity is chosen from the wallpaper's layout mode (fill→ResizeAspectFill, fit→ResizeAspect, stretch→Resize) with fill the default, and the v2 hand-fix is intact (`setFrame` + `setAutoresizingMask` in the resize path — `grep -rn "setFrame\|setAutoresizingMask" src/video.rs` matches).
49. **(F13 config layouts)** `grep -rn "layouts" src/config.rs` matches. Reading `src/config.rs`: `Config` has a `layouts` field (map path → layout) with `#[serde(default)]`; the layout struct has `mode`, `align`, `zoom`, `bg` with per-field defaults; invalid/unknown strings fall back to defaults instead of failing `load()`; `save()` persists layouts.
50. **(F14 UI section)** `grep -rn "Layout" src/ui.rs` and `grep -rn "Reset" src/ui.rs` both match. Reading `draw_right_panel` in `src/ui.rs`: a "Layout" section sits between the metadata and the Apply button, with mode selector, 3×3 alignment grid, zoom slider and color picker; for a video only the mode selector is enabled (Fill/Fit/Stretch) and alignment/zoom/color are disabled; for a shader no Layout section is drawn.
51. **(F13 uniforms + bg + tile)** `grep -rn "bg: vec4<f32>" src/gpu.rs` matches (image uniform struct). Reading `src/gpu.rs`: the image uniform buffer is 32 bytes (uv_scale @0, uv_offset @8, bg @16 — 16-byte aligned); the fragment shader returns the bg color for screen positions whose texture UV falls outside [0,1] (letterbox/padding); Tile repeats via `AddressMode::Repeat` sampler or `fract` in the shader (`grep -rn "Repeat\|fract" src/gpu.rs` matches) and the tile path does NOT hit the bg-outside-[0,1] branch (e.g. a separate fragment entry point selected per mode).
52. **(F14 live apply, no re-decode)** Reading `src/main.rs` + `src/ui.rs` + `src/gpu.rs`: a layout change on the ACTIVE wallpaper updates it without re-decoding the image — the change path only rewrites the UV uniform buffer / rebuilds the bind group (image) or sets `videoGravity` (video); no `image::open` or texture re-upload occurs in that path. The same handler updates `config.layouts` and calls `config::save`. (Visual confirmation is MANUAL AC54–55.)
53. **(runtime — fit layout persists)** From the repo root:
   ```sh
   CFG="$HOME/Library/Application Support/rustpaper/config.json"
   PNG="$PWD/wallpapers/sample.png"
   mkdir -p "$(dirname "$CFG")"; cp "$CFG" "$CFG.qa-bak" 2>/dev/null   # keep the user's real config
   printf '{\n  "wallpaper": "%s",\n  "fps": 30,\n  "paused": false,\n  "layouts": {\n    "%s": { "mode": "fit", "align": "center", "zoom": 1.0, "bg": "#000000" }\n  }\n}\n' "$PNG" "$PNG" > "$CFG"
   ./target/release/rustpaper --wallpaper "$PNG" 2>/dev/null &
   PID=$!
   sleep 10
   kill -0 $PID && echo FIT_ALIVE                       # must print FIT_ALIVE
   kill $PID; wait $PID 2>/dev/null
   grep -q '"mode"[[:space:]]*:[[:space:]]*"fit"' "$CFG" && echo FIT_PERSISTED   # must print FIT_PERSISTED
   if [ -f "$CFG.qa-bak" ]; then mv "$CFG.qa-bak" "$CFG"; else rm -f "$CFG"; fi   # restore the user's config
   ```
   Use the exact same absolute path string for both the `wallpaper` field and the `layouts` key. FIT_ALIVE and FIT_PERSISTED must both print.
54. **(MANUAL — image layout)** With `./target/release/rustpaper --ui` running: select `sample.png` → Apply. In the right-panel Layout section: (1) switch mode Fill → Fit: wallpaper letterboxes with black bars, live, no restart; (2) Stretch: image distorts to fill; (3) Center: 1:1 (cropped if larger than screen); (4) Tile: image repeats; (5) back to Fill, click alignment corners (top-left, bottom-right): the crop anchor moves; (6) move zoom slider to 200 %: image enlarges (more crop in Fill); (7) mode Fit, change bg color to red: bars turn red; (8) click Reset: back to Fill/center/100 %/black; (9) set mode Fit again, quit (tray → Quit), relaunch with `--ui`, select sample.png: layout shows Fit and the wallpaper renders letterboxed (persistence).
55. **(MANUAL — video layout)** Import (or drag onto the window) any `.mp4`, apply it, select it: the Layout section shows only Fill/Fit/Stretch selectable; Center/Tile are disabled; alignment grid, zoom slider and color picker are disabled. Switch Fill → Fit → Stretch: the video reframes live (cover → letterbox → distort).
56. **(MANUAL — shader has no layout)** Select `plasma.wgsl` in the library: no Layout section appears in the right panel (metadata + Apply only).

### v4 acceptance criteria (new: lock / login screen picture)

57. **(v4 regression)** QA re-runs the FULL v1 verification block, the FULL v2 verification block and the FULL v3 verification block from §6. Every automated criterion that passed before (AC1–AC39, AC43–AC53) must still pass. AC40–42 and AC54–56 remain SKIP-MANUAL.
58. **(F15 config `lock_sync`)** `grep -rn "lock_sync" src/config.rs` matches. Reading `src/config.rs`: `Config` has a `lock_sync: bool` field with `#[serde(default)]` (missing → `false`); `save()` persists it.
59. **(F15 unit tests)** `cargo test lockscreen_` exits 0 and `grep -rn "fn lockscreen_" src/ | wc -l` ≥ 3. The coverage list below is the binding check (QA reads the test bodies):
   a. output file naming: a pure function producing `<screen-index>-<hash>.png` — stable for the same (screen, content) pair, different when the content changes, and it embeds the screen index.
   b. old-file cleanup: given a temp directory with generated PNGs for several screens, the cleanup removes only the given screen's `<i>-*.png` files and keeps the others.
   c. config backward-compat: a v3-era JSON string without `lock_sync` (`{"wallpaper": "...", "fps": 30, "paused": false, "layouts": {}}`) deserializes without error and `lock_sync == false`; a config with `lock_sync: true` round-trips through JSON with the field name `lock_sync`.
60. **(F15 source evidence)** All of these match: `grep -rn "setDesktopImageURL" src/`; `grep -rn "desktopImageURLForScreen" src/`; `grep -rq "Set as Lock Screen" src/`; `grep -rq "Keep lock screen in sync" src/`; `grep -rq "Set Current as Lock Screen" src/`; `grep -rn "lock_sync" src/`. (objc2-app-kit's generated methods keep the ObjC selector names — `desktopImageURLForScreen`, `setDesktopImageURL_forScreen_options_error` — so the greps match real call sites.)
61. **(F15 CLI --set-lockscreen)** From the repo root, after saving the user's desktop picture per §6: `./target/release/rustpaper --set-lockscreen wallpapers/sample.png` exits 0, prints exactly one line per screen (screen count = the lines the §6 swift enumeration prints) matching `^screen [0-9]+\t/`, and every printed PNG path exists. Same for `wallpapers/plasma.wgsl`. `--set-lockscreen /tmp/nonexistent.xyzzy` → stderr contains `error:`, exit exactly 2; `--set-lockscreen /tmp/does_not_exist.wgsl` → same. After the two failing invocations, `--get-lockscreen` output is unchanged from before them.
62. **(F15 rendered PNGs are screen-sized)** For each `screen <i>\t<path>` line printed by a successful `--set-lockscreen`: `sips -g pixelWidth -g pixelHeight <path>` equals screen `i`'s pixel size, enumerated with the §6 command (`NSScreen.screens[i].frame` × `backingScaleFactor`, rounded). Check both the sample.png and the plasma.wgsl runs.
63. **(F15 CLI --get-lockscreen)** Immediately after a successful `--set-lockscreen wallpapers/plasma.wgsl`: `./target/release/rustpaper --get-lockscreen` exits 0, prints `screen <i>\t<path>` lines with the same count and order, and the path column equals the paths just printed by `--set-lockscreen` (empty `diff` of the two path columns).
64. **(F15 stale-file cleanup, runtime)** After `--set-lockscreen wallpapers/sample.png` followed by `--set-lockscreen wallpapers/plasma.wgsl` (both exit 0), `ls "$HOME/Library/Application Support/rustpaper/lockscreen/"` contains exactly one file matching `^0-` (and, on multi-screen setups, exactly one `i-*.png` per screen index i that was set): the older sample.png render was deleted after the successful set.
65. **(F15 UI + tray wiring)** Reading `src/ui.rs`: the right panel shows a "Set as Lock Screen" button for every kind (including shaders — no Layout section needed) and a "Keep lock screen in sync" checkbox between the metadata / Layout section and the Apply button; toggling the checkbox updates `config.lock_sync` and saves the config; NSWorkspace errors are displayed with `egui::Color32::RED` (`grep -rn "Color32::RED" src/ui.rs` matches), never `unwrap()`/panic. Reading `src/tray.rs`: the menu contains "Set Current as Lock Screen" after "Open Library…", wired to the currently applied wallpaper.
66. **(v4 constraint)** `find src -name '*.rs' | wc -l` ≤ 12. `cat Cargo.toml`: dependencies are still a subset of §2's allowed list (`objc2-app-kit` may enable the `NSWorkspace` feature; no other crate/feature additions without a §2 justification).

### v4 MANUAL criteria (require human interaction; QA marks SKIP-MANUAL, not PASS)

67. **(MANUAL — image lock screen)** In the library window select `sample.png`, set its Layout to Fit (black bars), click "Set as Lock Screen", then lock the screen (Ctrl-Cmd-Q): the lock screen picture shows the letterboxed render matching the live wallpaper's framing — not the raw uncropped file.
68. **(MANUAL — shader lock screen)** "Set as Lock Screen" on `plasma.wgsl` (or `--set-lockscreen wallpapers/plasma.wgsl`), lock the screen: the lock screen shows a rendered shader frame.
69. **(MANUAL — video lock screen)** Apply any video, "Set as Lock Screen", lock the screen: the lock screen shows the video's first frame aspect-filled to the screen.
70. **(MANUAL — sync + tray)** Turn on "Keep lock screen in sync", Apply a different wallpaper, lock the screen: the lock screen shows the newly applied wallpaper. Turn sync off; use the tray item "Set Current as Lock Screen": the lock screen updates to the current wallpaper.

## 5. Non-goals

No workshop/online store, no audio, no interactive/mouse-reactive wallpapers, no web wallpapers, no per-monitor different wallpapers, no auto-start login item, no code signing/notarization, no .app bundling, no settings GUI beyond the tray menu. **v2 additions**: no shader editor, no playlists/rotation, no user-configurable shader properties, no .app bundling. **v3 additions**: no per-monitor layouts (one layout per wallpaper, applied to all screens), no crop-rectangle editor, no rotation/flip, no layout for shaders, no layout controls in the tray menu. **v4 additions**: no animated lock screen; no FileVault pre-boot login screen (it needs admin rights and writes under `/Library` — out of scope); no changing other users' login pictures; no per-Space pictures.

## 6. Verification commands

QA runs these from the repo root, in order. AC numbers in comments map to §4.

```sh
# --- static (AC1-5, 18-22) ---
cargo build --release                                   # AC1: exit 0
cargo clippy --release -- -D warnings                   # AC2: exit 0
cargo test                                              # AC3, AC5: exit 0
ls wallpapers/*.wgsl | wc -l                            # AC5: >= 3
find src -name '*.rs' | wc -l                           # AC20: <= 8 (superseded by AC37: <= 12)
grep -rn "kCGDesktopWindowLevel" src/                   # AC4
grep -rn "CanJoinAllSpaces\|Stationary\|IgnoresCycle" src/  # AC4
grep -rin "ignoresMouseEvents" src/                      # AC4 (fix typo: missing 'e')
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
cp "$CFG" "$CFG.qa-bak" 2>/dev/null; rm -f "$CFG"        # back up the user's real config first
./target/release/rustpaper --wallpaper "$PWD/wallpapers/plasma.wgsl" 2>/dev/null &
PID=$!; sleep 4; kill $PID; wait $PID 2>/dev/null
cat "$CFG"                                              # wallpaper ends with plasma.wgsl, fps 30, paused false
RUST_LOG=info ./target/release/rustpaper 2>/tmp/rp_restore.log &   # relaunch, no args
PID=$!; sleep 5; kill -0 $PID && echo RESTORE_ALIVE
grep -i "plasma" /tmp/rp_restore.log                    # restored wallpaper logged
kill $PID; wait $PID 2>/dev/null
[ -f "$CFG.qa-bak" ] && mv "$CFG.qa-bak" "$CFG"          # restore the user's config

# --- cleanup ---
pkill -f 'target/release/rustpaper' 2>/dev/null; true
```

### v2 verification commands (library window)

```sh
# --- v2 static checks (AC23-39) ---
cargo build --release                                   # AC23: exit 0
cargo clippy --release -- -D warnings                   # AC24: exit 0
grep -c '^name = "wgpu"$' Cargo.lock                   # AC25: must print 1
cargo tree -i wgpu --depth 0                            # AC25: exit 0, prints "wgpu v30."
grep -E '^wgpu = .*"30' Cargo.toml                     # AC38
grep -E '^naga = .*"30' Cargo.toml                     # AC38 (dev-dependency)
grep -A1 '^name = "wgpu"$' Cargo.lock                  # AC38: version = "30.

# v2 source evidence greps
grep -rn "Open Library" src/                            # AC27: tray menu item
grep -rn "search\|filter" src/                     # AC28: search/filter logic
grep -rn "\"All\"\|\"Image\"\|\"Shader\"\|\"Video\"" src/          # AC29: kind tabs
grep -rn "Apply" src/                              # AC30: Apply button
grep -rn "Import\|rfd\|NSOpenPanel" src/                # AC31: import file picker
grep -rn "Refresh" src/                            # AC32: Refresh button
grep -rn "DroppedFile\|HoveredFile" src/                # AC33: drag-drop handling
grep -rn "AVAssetImageGenerator" src/                   # AC34: video thumbnail
grep -rn "Regular" src/ && grep -rn "Accessory" src/    # AC43: Dock policy switch

# v2 unit tests
cargo test                                              # AC39: search/filter, cache key, import copy

# --- v2 runtime smoke (AC26, AC35, AC36) ---
./target/release/rustpaper --ui 2>/tmp/rp_ui.log &
PID=$!
sleep 10
kill -0 $PID && echo UI_ALIVE                           # AC26: must print UI_ALIVE

# AC26: check for library window (requires scripts/windows.swift, see §7)
swift scripts/windows.swift                             # AC26: must print LIBRARY_WINDOW_FOUND

# AC35: thumbnail cache files exist
LIBRARY="$HOME/Library/Application Support/rustpaper/wallpapers"
THUMBS="$HOME/Library/Application Support/rustpaper/thumbs"
WALLPAPER_COUNT=$(ls "$LIBRARY" | grep -E '\.(png|jpg|jpeg|wgsl|mp4|mov)$' | wc -l)
THUMB_COUNT=$(ls "$THUMBS" 2>/dev/null | wc -l)
echo "WALLPAPERS=$WALLPAPER_COUNT THUMBS=$THUMB_COUNT" # AC35: THUMB_COUNT >= WALLPAPER_COUNT

# AC36: idle CPU < 15%
for i in 1 2 3 4 5; do ps -p $PID -o %cpu=; sleep 2; done | awk '{s+=$1; n++} END {printf "UI_AVG_CPU=%.1f\n", s/n}'  # < 15
kill $PID; wait $PID 2>/dev/null

# v2 file count (AC37)
find src -name '*.rs' | wc -l                           # AC37: <= 12

# --- v2 MANUAL criteria (AC40-42): require human ---
# QA marks these SKIP-MANUAL with a note; see §4 for exact steps.

# --- cleanup (v2) ---
pkill -f 'target/release/rustpaper' 2>/dev/null; true
```

### v3 verification commands (layout per wallpaper)

```sh
# --- v3 static checks (AC44-52) ---
cargo build --release                                   # AC44: exit 0 (also re-runs AC1)
cargo clippy --release -- -D warnings                   # AC44: exit 0 (also re-runs AC2)
cargo test                                              # AC44/AC46: exit 0 (all v1+v2+v3 tests)
cargo test layout_                                      # AC46: exit 0, runs the layout_ tests
grep -rn "fn layout_" src/ | wc -l                      # AC46: >= 7 (coverage list in AC46 is binding)
grep -rn "fn layout_uv" src/                            # AC45: matches (wallpaper.rs)
grep -rn "layout_uv" src/gpu.rs                         # AC45: matches
for m in fill fit stretch center tile; do grep -rq "\"$m\"" src/ || echo "MISSING $m"; done   # AC47: prints nothing
for w in Fill Fit Stretch Center Tile; do grep -rq "$w" src/ui.rs || echo "MISSING $w"; done   # AC47: prints nothing
grep -rnE "AVLayerVideoGravityResizeAspect([^F]|$)" src/    # AC48: video Fit gravity
grep -rnE "AVLayerVideoGravityResize([^A]|$)" src/          # AC48: video Stretch gravity
grep -rn "setFrame\|setAutoresizingMask" src/video.rs   # AC48: v2 hand-fix intact
grep -rn "layouts" src/config.rs                        # AC49: matches
grep -rn "Layout" src/ui.rs                             # AC50: matches
grep -rn "Reset" src/ui.rs                              # AC50: matches
grep -rn "bg: vec4<f32>" src/gpu.rs                     # AC51: matches
grep -rn "Repeat\|fract" src/gpu.rs                     # AC51: tile mechanism

# --- v3 runtime (AC53): pre-seeded fit layout survives a run ---
CFG="$HOME/Library/Application Support/rustpaper/config.json"
PNG="$PWD/wallpapers/sample.png"
mkdir -p "$(dirname "$CFG")"; cp "$CFG" "$CFG.qa-bak" 2>/dev/null   # keep the user's real config
printf '{\n  "wallpaper": "%s",\n  "fps": 30,\n  "paused": false,\n  "layouts": {\n    "%s": { "mode": "fit", "align": "center", "zoom": 1.0, "bg": "#000000" }\n  }\n}\n' "$PNG" "$PNG" > "$CFG"
./target/release/rustpaper --wallpaper "$PNG" 2>/dev/null &
PID=$!
sleep 10
kill -0 $PID && echo FIT_ALIVE                          # AC53: must print FIT_ALIVE
kill $PID; wait $PID 2>/dev/null
grep -q '"mode"[[:space:]]*:[[:space:]]*"fit"' "$CFG" && echo FIT_PERSISTED   # AC53: must print FIT_PERSISTED
if [ -f "$CFG.qa-bak" ]; then mv "$CFG.qa-bak" "$CFG"; else rm -f "$CFG"; fi   # restore the user's config

# --- v3 file count / crates (regression) ---
find src -name '*.rs' | wc -l                           # AC37: <= 12
cat Cargo.toml                                          # AC22/§2: no new crates beyond the allowed list

# --- v3 MANUAL criteria (AC54-56): require human ---
# QA marks these SKIP-MANUAL with a note; see §4 for exact steps.

# --- cleanup (v3) ---
pkill -f 'target/release/rustpaper' 2>/dev/null; true
```

### v4 verification commands (lock / login screen picture)

```sh
# --- v4 preamble: SAVE the user's real desktop picture (MANDATORY before any
# --- command that changes it; the epilogue restores it, also on early exit)
CFG="$HOME/Library/Application Support/rustpaper/config.json"
cp "$CFG" "$CFG.qa-bak" 2>/dev/null                        # config backup (as v3)
swift -e 'import AppKit; for (i, s) in NSScreen.screens.enumerated() { print("screen \(i)\t\(NSWorkspace.shared.desktopImageURL(for: s)?.path ?? "")") }' > /tmp/rp_lockscreen_orig.tsv   # saved WITHOUT the app under test
cp /tmp/rp_lockscreen_orig.tsv "$HOME/Library/Application Support/rustpaper/lockscreen_orig.qa-bak.tsv"   # durable copy until restore is verified
cat /tmp/rp_lockscreen_orig.tsv                            # >=1 line: screen <i><TAB><path>; if empty, STOP
# screen pixel sizes for AC62 (one line per screen):
swift -e 'import AppKit; for (i, s) in NSScreen.screens.enumerated() { let f = s.frame; let k = s.backingScaleFactor; print("screen \(i) px=\(Int(f.width*k))x\(Int(f.height*k))") }'

# --- v4 static checks (AC58, AC60, AC65, AC66) ---
grep -rn "lock_sync" src/config.rs                         # AC58: matches
grep -rn "setDesktopImageURL" src/                         # AC60: matches
grep -rn "desktopImageURLForScreen" src/                   # AC60: matches
for s in "Set as Lock Screen" "Keep lock screen in sync" "Set Current as Lock Screen"; do grep -rq "$s" src/ || echo "MISSING $s"; done  # AC60: prints nothing
grep -rn "lock_sync" src/                                  # AC60: matches
grep -rn "Color32::RED" src/ui.rs                          # AC65: matches
find src -name '*.rs' | wc -l                              # AC66: <= 12
cat Cargo.toml                                             # AC66: deps still a subset of §2

# --- v4 unit tests (AC59) ---
cargo test                                                 # AC59: exit 0, includes the lockscreen_ tests
cargo test lockscreen_                                     # AC59: >= 3 passed

# --- v4 runtime (AC61-64): CHANGES the desktop picture; the epilogue restores it ---
./target/release/rustpaper --set-lockscreen wallpapers/sample.png > /tmp/rp_lock_set_png.tsv; echo "exit=$?"     # AC61: exit=0
cat /tmp/rp_lock_set_png.tsv                                                                                       # AC61: one line per screen
./target/release/rustpaper --set-lockscreen wallpapers/plasma.wgsl > /tmp/rp_lock_set_wgsl.tsv; echo "exit=$?"    # AC61: exit=0
# AC62: every printed PNG matches its screen's pixel size from the swift enumeration above:
cut -f2 /tmp/rp_lock_set_png.tsv | while read -r p; do sips -g pixelWidth -g pixelHeight "$p"; done
# AC63:
./target/release/rustpaper --get-lockscreen > /tmp/rp_lock_now.tsv
diff <(cut -f2 /tmp/rp_lock_set_wgsl.tsv) <(cut -f2 /tmp/rp_lock_now.tsv) && echo GET_LOCKSCREEN_MATCHES
# AC61 failure cases (must not change any screen's picture):
./target/release/rustpaper --set-lockscreen /tmp/nonexistent.xyzzy; echo "exit=$?"     # exit=2, stderr error:
./target/release/rustpaper --set-lockscreen /tmp/does_not_exist.wgsl; echo "exit=$?"   # exit=2, stderr error:
./target/release/rustpaper --get-lockscreen | diff - /tmp/rp_lock_now.tsv && echo FAILED_RUNS_CHANGED_NOTHING
# AC64: after the two successful sets (sample.png, then plasma.wgsl):
ls "$HOME/Library/Application Support/rustpaper/lockscreen/" | grep -c '^0-'           # exactly 1 (per screen index on multi-screen)

# --- v4 epilogue: RESTORE the user's desktop picture + config (even on early exit) ---
# Per-screen restore from the saved TSV via the same NSWorkspace API the app uses
# (verified on the dev machine; handles any file type, incl. .heic):
swift -e 'import AppKit; let ws = NSWorkspace.shared; for line in (try String(contentsOfFile: "/tmp/rp_lockscreen_orig.tsv", encoding: .utf8)).split(separator: "\n") { let parts = line.split(separator: "\t", maxSplits: 1); guard parts.count == 2, let tag = parts[0].split(separator: " ").last, let i = Int(tag), i < NSScreen.screens.count else { continue }; try ws.setDesktopImageURL(URL(fileURLWithPath: String(parts[1])), for: NSScreen.screens[i]) }'
# Simple uniform fallback (single-screen setups; sets ALL desktops to the saved primary picture):
#   ORIG=$(head -1 /tmp/rp_lockscreen_orig.tsv | cut -f2-)
#   osascript -e "tell application \"System Events\" to tell every desktop to set picture to \"$ORIG\""
# Verify the restore:
./target/release/rustpaper --get-lockscreen > /tmp/rp_lock_restored.tsv
diff /tmp/rp_lockscreen_orig.tsv /tmp/rp_lock_restored.tsv && echo LOCKSCREEN_RESTORED
[ -f "$CFG.qa-bak" ] && mv "$CFG.qa-bak" "$CFG"            # restore the user's config
diff /tmp/rp_lockscreen_orig.tsv /tmp/rp_lock_restored.tsv >/dev/null && rm -f "$HOME/Library/Application Support/rustpaper/lockscreen_orig.qa-bak.tsv"   # keep the durable copy if restore failed
rm -f /tmp/rp_lockscreen_orig.tsv /tmp/rp_lock_now.tsv /tmp/rp_lock_restored.tsv /tmp/rp_lock_set_png.tsv /tmp/rp_lock_set_wgsl.tsv

# --- cleanup (v4) ---
pkill -f 'target/release/rustpaper' 2>/dev/null; true
```

## 7. Risks / notes for DEV

- **QA must not destroy the user's real config**: every block that writes or deletes `~/Library/Application Support/rustpaper/config.json` backs it up to `config.json.qa-bak` first and restores it afterwards (also on early exit).

- **Threads**: ALL AppKit/objc2 calls (window creation/reconfiguration, NSWorkspace, NSNotificationCenter observers, tray menu callbacks, AVPlayerLayer mutations) must happen on the main thread. Run the winit event loop on the main thread; drive rendering from winit's `AboutToWait`/request-redraw or a main-thread timer — do NOT spawn threads that touch AppKit objects. `AVQueuePlayer` has its own internal playback thread; that is fine, but only touch it from the main thread.
- **winit → NSWindow**: winit's `Window` exposes the `NSView`/`NSWindow` via `raw_window_handle` (`HasWindowHandle`); `objc2::rc::Id`/msg-send the `NSWindow` from the view's `window` property or cast the window handle's `raw` pointer. Reconfigure level/collectionBehavior/ignoresMouseEvents AFTER the window is created (winit has no API for desktop-level windows). Set `NSWindow.setReleasedWhenClosed(false)` to avoid crashes on teardown.
- **wgpu surface**: create the surface from the winit window (wgpu's winit support / raw handle). The `NSView` must be layer-backed for the video path: ensure `view.setWantsLayer(true)` and add the `AVPlayerLayer` as a sublayer of `view.layer`. For video wallpapers do NOT create a wgpu surface at all.
- **Winit window flags**: `Window::default_attributes().with_decorations(false).with_resizable(false).with_visible(true)` plus position/size from the screen frame. If a titlebar remnant remains, call `setStyleMask:` with `NSWindowStyleMask::Borderless` via objc2.
- **CGWindowLevelForKey**: lives in CoreGraphics and `objc2-core-graphics` is NOT allowed. Declare it yourself: `#[link(name = "CoreGraphics", kind = "framework")] extern "C" { fn CGWindowLevelForKey(key: i32) -> i32; }` with `const kCGDesktopWindowLevelKey: i32 = 2;` (keep that exact constant name so AC4 grep matches).
- **Occlusion bit**: `NSWindowOcclusionState::NSWindowOcclusionStateVisible` is a bitflag; test with `&`.
- **`%cpu` note**: `ps -o %cpu=` is a lifetime average including startup; if the smoke CPU number is marginal, verify the frame cap is actually engaged (log or `log::debug` frame pacing) before optimizing.
- **GUI session required**: smokes (AC14–17) need a logged-in macOS session; windows render at desktop level behind icons — this is expected, they will not appear in front.
- **naga version**: use the `naga` dev-dependency version compatible with the `wgpu` version chosen; test parses WGSL text, no GPU device needed.

### v2 implementation notes

- **egui integration**: use `egui-winit` to create a winit window and `egui-wgpu` to create the wgpu surface/renderer. The library window runs in the same winit event loop as the wallpaper windows. egui's `Context` and `State` are stored in the `App` struct.
- **wgpu downgrade**: `egui-wgpu 0.38` requires `wgpu ^30`; v1 uses `wgpu 31`. Downgrade the app to `wgpu 30` (and `naga 30` dev-dependency) so `Cargo.lock` contains exactly one wgpu version. QA checks with `cargo tree -d | grep -c wgpu` (must be 1) and `cargo tree | grep wgpu@` (must show only 30.x).
- **Activation policy switch**: when the library window becomes visible, call `NSApp.setActivationPolicy(NSApplicationActivationPolicyRegular)` via objc2; when hidden, back to `Accessory`. This is a manual toggle triggered by `WindowEvent::CloseRequested` on the library window (hide, do not exit) and by the tray "Open Library…" menu item.
- **Thumbnails off-thread**: generate thumbnails on a background thread (std::thread or a thread pool) to avoid blocking the UI thread. Send the finished thumbnail data back via the event loop proxy or an `Arc<Mutex<>>` cache. Cache key = hash of `(absolute path, mtime)`.
- **AVAssetImageGenerator**: objc2 `AVAssetImageGenerator` is used to extract the first frame from a video. Example: `AVAssetImageGenerator::new(asset)`, `generator.copyCGImageAtTime_timeActual(CMTimeMake(0, 1), ...)`. The extracted `CGImage` is saved as a PNG thumbnail.
- **Drag-drop**: handle `WindowEvent::HoveredFile` and `WindowEvent::DroppedFile` in the library window's event handler. On drop, copy the file into the library folder (same as the "Import…" button).
- **Live sync**: when a wallpaper is applied (from either tray or window), both UIs read the same `App.active_path` and refresh their respective widgets. The tray menu is rebuilt via `refresh_tray`; the egui grid re-renders on the next frame.
- **Refresh button**: the "Refresh" button in the library window re-reads the library folder (calls `config::list_wallpapers`) and updates the egui grid. No file watcher is needed; the user manually triggers a refresh after adding files via Finder.
- **scripts/windows.swift**: a short Swift script that uses `CGWindowListCopyWindowInfo` to list all windows, filters for those owned by rustpaper with layer 0 and size ≥900×600, and prints `LIBRARY_WINDOW_FOUND` if any match. Example structure:
  ```swift
  import Cocoa
  let windowList = CGWindowListCopyWindowInfo([.optionAll], kCGNullWindowID) as? [[String: Any]]
  let rustpaperWindows = windowList?.filter { dict in
      guard let owner = dict[kCGWindowOwnerName as String] as? String, owner == "rustpaper",
            let layer = dict[kCGWindowLayer as String] as? Int, layer == 0,
            let bounds = dict[kCGWindowBounds as String] as? [String: Any],
            let width = bounds["Width"] as? Double, let height = bounds["Height"] as? Double
      else { return false }
      return width >= 900 && height >= 600
  }
  if let windows = rustpaperWindows, !windows.isEmpty {
      print("LIBRARY_WINDOW_FOUND")
  }
  ```
  QA runs this as `swift scripts/windows.swift` after launching `rustpaper --ui`.

### v3 implementation notes

- **Pure layout math** (`src/wallpaper.rs`): add `pub fn layout_uv(mode, align, zoom, img_w, img_h, win_w, win_h) -> ([f32; 2], [f32; 2])` returning `(uv_scale, uv_offset)` in the SAME convention `create_image_bind_group` uses today (screen_uv * uv_scale + uv_offset maps the screen onto the texture). Keep `aspect_fill` (or express it via `layout_uv(Fill, Center, 1.0, ...)`) so the AC3 tests keep passing. Modes: Fill = cover (max-ratio scale); Fit = contain (min-ratio scale, bars outside [0,1] get bg); Stretch = uv_scale/uv_offset map the full window onto the full image (ignore aspect); Center = 1:1 pixels (scale = 1/win in UV terms; crop if image larger, pad if smaller); Tile = uv_scale > 1 repeating (e.g. `win/img` per axis at 1:1). Alignment (3×3 anchor) shifts the offset for Fill/Fit/Center; zoom multiplies the effective scale AFTER the mode (Fill/Fit/Center only), clamped 1.0–3.0.
- **Uniform struct** (`src/gpu.rs`): `ImageUniforms` becomes `{ uv_scale: vec2<f32>, uv_offset: vec2<f32>, bg: vec4<f32> }` = 32 bytes, 16-byte aligned (uv_scale @0, uv_offset @8, bg @16). Grow the buffer from 16 to 32 bytes and write bg from the layout's `#rrggbb`.
- **Letterbox vs Tile in one shader**: the "outside [0,1] → bg" rule must apply to Fill/Fit/Center/Stretch-but-padded cases but must NOT apply to Tile (Tile wraps, never shows bars). Cleanest: keep ONE fragment entry point for the bg/tile decision via a uniform flag, or compile a second fragment entry point (e.g. `fs_tile` using `fract(uv)` with a `Repeat`-style sampler) and pick the pipeline/entry per mode at bind-group creation. Either is acceptable; AC51 only requires the tile path not hit the bg branch and `Repeat|fract` to appear.
- **Sampler**: for Tile use `AddressMode::Repeat` (or `fract` in-shader with ClampToEdge); other modes keep ClampToEdge.
- **Config** (`src/config.rs`): `Config` gains `#[serde(default)] pub layouts: HashMap<String, Layout>` where `Layout { mode: Mode (serde rename_all lowercase), align: Align, zoom: f32 = 1.0, bg: String = "#000000" }`. Unknown mode/align strings must deserialize to defaults, not fail — use `#[serde(default)]` per field plus a custom deserializer or `Option` + fallback so `load()` never errors on a hand-edited config (F4 spirit). `save()` already serializes the whole `Config`, so layouts persist automatically. Key = the wallpaper's absolute path string exactly as stored in `config.wallpaper` / used by the UI (AC53 depends on key equality).
- **Live apply without re-decode**: `Gpu::ensure_image` early-returns when the texture exists — a layout change must NOT call it again. Instead recompute `layout_uv` and rewrite the existing UV buffer (`queue.write_buffer`) or rebuild just the bind group; for video call `setVideoGravity` on the existing `AVPlayerLayer` (main thread). Then `config::save`. The library window repaints on the next `request_repaint`.
- **Video gravity map** (`src/video.rs`): fill → `AVLayerVideoGravityResizeAspectFill`, fit → `AVLayerVideoGravityResizeAspect`, stretch → `AVLayerVideoGravityResize`. Keep the hand-fixed `setFrame` + autoresizing path (AC48) — gravity changes don't affect frame sizing.
- **UI** (`src/ui.rs`): extend `UiIntent` (e.g. `SetLayout(PathBuf, Layout)`); draw the Layout section in `draw_right_panel` between the metadata labels and the Apply button. Use egui built-ins only: `egui::ComboBox`/`selectable_label` for mode, a 3×3 `egui::Grid` of buttons for alignment, `egui::Slider::new(&mut z, 1.0..=3.0)` for zoom, `egui::color_edit::ColorButton`/`color_picker` for bg. Disable (not hide) alignment/zoom/color for videos; hide the whole section for shaders. "Reset" writes the default layout. Changes on the ACTIVE wallpaper apply live via the intent path; changes on a non-active wallpaper just persist (applied when it becomes active).
- **No new crates, ≤12 src files**: everything above fits existing modules (`wallpaper.rs`, `config.rs`, `gpu.rs`, `video.rs`, `ui.rs`, `main.rs`). Do not add new `src/` files unless the 12-file cap forces it.
- **Preserve hand-fixes**: `src/video.rs` uses `setFrame` + autoresizing (not `setBounds`); `src/ui.rs` grid cards are painted with the painter (not `ui.put`). v3 changes must not regress these.

### v4 implementation notes

- **Why the real picture must be set**: rustpaper's windows sit at desktop level (F1) and never touch the user's desktop picture, but macOS 14+ shows that real picture on the lock screen and the login window. Setting it needs no admin rights: `NSWorkspace.sharedWorkspace().setDesktopImageURL:forScreen:options:error:` (objc2-app-kit, `NSWorkspace` feature); read it back with `desktopImageURLForScreen:`. objc2-app-kit's generated methods keep the ObjC selector names (`setDesktopImageURL_forScreen_options_error`, `desktopImageURLForScreen`), so the AC60 greps match real call sites.
- **Per-screen rendering**: enumerate `NSScreen.screens()` (the same list/index `src/window.rs` uses); pixel size = `frame` × `backingScaleFactor` (points → pixels). Reuse existing machinery, do not rebuild it: `thumbnails.rs`'s `render_shader_offscreen` renders a WGSL frame at any (width, height, time) offscreen (shader lock picture = time 1.0 at screen pixels); `thumbnails.rs`'s `AVAssetImageGenerator` + `CGBitmapContext` path extracts a video's first frame (video lock picture = that frame aspect-fill resized to screen pixels — NOT the thumbnail downscale, which caps at 300 px); image lock pictures apply the wallpaper's F13 layout (the `layout_uv` convention from `src/wallpaper.rs` / `src/gpu.rs`) when rendering to a screen-sized buffer.
- **File naming + cleanup** (`lockscreen/<screen-index>-<hash>.png`): no new crates — a tiny hand-rolled content hash (e.g. FNV-1a over the PNG bytes) is enough; the `lockscreen_` unit tests fix the behavior (stable per (screen, content), changes when content changes). macOS caches desktop pictures by URL, hence the fresh file name each time; after a successful set for screen i, delete the older `lockscreen/i-*.png` files and keep other screens' files.
- **Threading**: NSWorkspace/NSScreen/AVAssetImageGenerator calls stay on the main thread. CLI modes (`--set-lockscreen`, `--get-lockscreen`) run on the process main thread without an event loop (like `--list`); in-app, the button / tray item / sync-on-Apply go through the winit event loop like the other AppKit actions.
- **Config**: `Config` gains `lock_sync: bool` with `#[serde(default)]` (v3-era configs without it parse → `false`); the existing `save()` persists it. With "Keep lock screen in sync" on, every Apply path also runs the set-lockscreen flow for the applied wallpaper.
- **QA restore path**: §6's v4 epilogue restores each screen from the saved `--get-lockscreen` TSV; both the swift per-screen command and the osascript fallback were verified on the dev machine as exact no-ops. Note: `--set-lockscreen` itself cannot restore a saved original whose extension is unsupported (e.g. `.heic`) — restoration uses the epilogue commands, never `--set-lockscreen`.
- **Regression**: AC57 re-runs everything from v1–v3; preserve all hand-fixes and behavior (video.rs `setFrame`+autoresizing, ui.rs painter cards, single wgpu version, ≤12 src files).