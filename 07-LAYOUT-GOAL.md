You are the ORCHESTRATOR for project `rustpaper` (v3). Work ONLY in the current directory.
This step = PHASE 1 only. Do NOT write code. Do NOT spawn subagents yet.

v2 is done (QA_REPORT.v2.round1.md: PASS). Since then two layout bugs were fixed by hand: the video AVPlayerLayer now uses `setFrame` + autoresizing (it only covered a quarter of the screen), and grid cards are painted with the painter instead of `ui.put` (cells were scrambled). Read GOAL.md, `src/wallpaper.rs` (aspect-fill math), `src/gpu.rs` (image uniforms `uv_scale`/`uv_offset`), `src/video.rs`, `src/config.rs`, `src/ui.rs`.

## PHASE 1 — Extend GOAL.md for v3: image layout controls
Update GOAL.md in place. Keep every v1/v2 criterion as a regression check. Every new line must be objectively checkable.

### F13 Layout per wallpaper
- **Scale mode**: `Fill` (aspect-fill, cover — current behavior, default), `Fit` (aspect-fit, letterbox with a background color), `Stretch` (ignore aspect), `Center` (1:1 pixels, no scaling, cropped or padded), `Tile` (repeat at 1:1).
- **Alignment** (used by Fill/Fit/Center): 3×3 anchor — top-left … center … bottom-right. Default center.
- **Zoom**: 100–300 %, default 100 %, applied after the scale mode (Fill/Fit/Center only).
- **Background color** for letterbox/padding areas: default black, chosen from a color picker.
- Applies to **image** wallpapers fully. For **video**: only Fill / Fit / Stretch (map to AVLayerVideoGravity ResizeAspectFill / ResizeAspect / Resize); other controls are disabled in the UI for video. **Shaders**: no layout controls (they always render full screen).
- Stored per wallpaper path in config.json (e.g. `"layouts": { "<path>": { "mode": "fit", "align": "center", "zoom": 1.0, "bg": "#000000" } }`); missing entry = defaults; old config.json without `layouts` must still load (serde default).

### F14 Layout UI
- In the library window's right panel, under the metadata, a "Layout" section for the selected wallpaper: mode selector, 3×3 alignment grid, zoom slider, color picker, and a "Reset" button.
- Changes apply LIVE to the wallpaper if the selected wallpaper is the active one (within one frame, no re-decode of the image), and persist to config.json.
- Not in the tray menu.

### Tech notes for GOAL.md
- Generalize the pure math: replace/extend `aspect_fill` with `layout_uv(mode, align, zoom, img_w, img_h, win_w, win_h) -> (uv_scale, uv_offset)` (pure, unit-tested) and feed the existing image uniforms. Tile = sampler AddressMode::Repeat (or `fract` in the shader); letterbox = shader returns the bg color outside [0,1] UV — add `bg: vec4<f32>` to the image uniform struct (mind 16-byte alignment).
- Unit tests: each mode × at least one non-center alignment, zoom > 1, Tile UV > 1, config backward-compat (v2 JSON without `layouts` parses), round-trip with layouts.
- No new crates (egui has a color picker).

### Acceptance criteria must include
- All previous automated criteria still pass.
- `cargo test` includes the layout tests above (name them so QA can grep: `layout_`).
- grep evidence: `Fill`/`Fit`/`Stretch`/`Center`/`Tile` in src; `AVLayerVideoGravityResizeAspect` and `AVLayerVideoGravityResize` used for video; `layouts` in config.rs; a "Layout" section and "Reset" button in ui.rs.
- Runtime: start with `--wallpaper wallpapers/sample.png`, write a config with `mode: fit` for it before launch, app stays alive 10 s and config.json still contains that layout after exit.
- **MANUAL** items with exact steps: switching each mode on sample.png and on a video, alignment corners, zoom, bg color in Fit letterbox, Reset, persistence after relaunch.

### Non-goals (v3)
Per-monitor layouts, crop rectangle editor, rotation/flip, layout for shaders, layout controls in the tray.

When done: re-read GOAL.md once, fix anything not verifiable, print the v3 acceptance-criteria list, and STOP. Wait for my review before Phase 2.
