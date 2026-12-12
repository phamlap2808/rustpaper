You are the ORCHESTRATOR for project `rustpaper` (v2). Work ONLY in the current directory.
This step = PHASE 1 only. Do NOT write code. Do NOT spawn subagents yet.

v1 is done: read `GOAL.md` (all 22 criteria passed, see `QA_REPORT.md`) and skim `src/` to learn the current structure.

## PHASE 1 — Extend the goal
Update `GOAL.md` in place for v2. Keep every v1 feature and acceptance criterion (they become regression checks); only change a v1 line when v2 forces it, and say so. Also fix the AC4 grep typo (`ignoresmousevents` → `ignoresMouseEvents`, case-insensitive grep). Every new line must be objectively checkable.

### v2 product: a library window (GUI), in the spirit of Wallpaper Engine's browser
Original design: no copied names, icons, layout assets or colors from Wallpaper Engine.

- **F8 Library window**: a normal, resizable, titled window "rustpaper" (min 900×600). Opens from the tray item "Open Library…" and on launch with `--ui`. Closing it only hides it; the app keeps running in the tray. The Dock icon may appear only while this window is open (switch activation policy Regular ↔ Accessory), or never — GOAL must pick one and make it checkable.
- **F9 Layout**:
  - Top bar: search box (filters by file name, case-insensitive) and kind filter tabs `All / Image / Shader / Video`.
  - Center: grid of thumbnail cards (name under each; the active wallpaper card is highlighted). Grid reflows with window width.
  - Right panel for the selected card: large preview, name, kind, file size, resolution when known, and an **Apply** button (applies to all screens, same as the tray, and persists to config.json).
  - Bottom bar: Pause/Resume toggle, FPS 30/60 selector, "Open Folder", "Import…" button.
- **F10 Thumbnails**: image → downscaled image; shader → one frame rendered offscreen (time = 1.0) with the existing shader pipeline; video → first frame via `AVAssetImageGenerator`. Generated off the UI thread where possible and cached at `~/Library/Application Support/rustpaper/thumbs/` (keyed by path + mtime). A broken file gets a placeholder card, never a crash.
- **F11 Import**: "Import…" opens a native file picker (`NSOpenPanel` via objc2, or the `rfd` crate) filtered to supported extensions; the file is copied into the library folder and appears in the grid without restart. Dropping a file onto the window does the same.
- **F12 Live sync**: tray and window stay consistent — applying from either updates the checkmark/highlight in the other within one frame; a file added to the library folder by Finder appears after the user clicks a "Refresh" button (no file watcher needed).

### Tech constraints (decided, put them in GOAL.md)
- GUI = `egui` integrated into the EXISTING winit event loop via `egui-winit` + `egui-wgpu` (same process, same loop, one more winit window). No eframe (it would own a second event loop), no web view, no Swift.
- `egui-wgpu 0.38` requires `wgpu ^30` while v1 uses `wgpu 31`: GOAL must say to downgrade the app to `wgpu 30` (and matching `naga` dev-dependency) so there is exactly ONE wgpu version in `Cargo.lock` — QA checks with `cargo tree -d | grep -c wgpu` or equivalent.
- New allowed crates: `egui`, `egui-winit`, `egui-wgpu`, optionally `rfd`. Anything else must be justified.
- Source-file cap raised to ~12 files under `src/`.
- Unit tests to add: search/filter logic, thumbnail cache key, import copying (into a temp dir).

### Acceptance criteria for v2 must include, with exact commands
- All v1 checks still pass (build, clippy -D warnings, tests, --list, bad extension exit 2, smokes).
- `./target/release/rustpaper --ui &` stays alive ≥10 s and a window owned by rustpaper with a normal (layer 0) level and size ≥900×600 exists — give QA a ready-made check (e.g. a short `swift` script using `CGWindowListCopyWindowInfo`, saved as `scripts/windows.swift`), plus the v1 desktop-level windows still exist.
- Thumbnail cache files exist for every library item after the UI has been open 10 s.
- grep evidence for: tray item "Open Library", search filter, kind tabs, Apply, Import, Refresh, drag-drop handling, AVAssetImageGenerator.
- Average CPU with the library window open and idle < 15 % (5 `ps` samples).
- Things that need a human (visual layout, clicking) are listed as **MANUAL** items with exact steps for the user; QA marks them SKIP-MANUAL, not PASS.

### Non-goals (v2)
Workshop/online store, editor for shaders, per-monitor different wallpapers, playlists/rotation, user-configurable shader properties, audio, .app bundling.

When done: re-read GOAL.md once, fix anything not verifiable, print the full v2 acceptance-criteria list, and STOP. Wait for my review before Phase 2.
