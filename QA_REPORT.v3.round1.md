# QA_REPORT.v3.round1.md — rustpaper v3 round 1

QA verification of all acceptance criteria AC1–AC56 against the frozen `GOAL.md`.
Date: 2026-12-07. Method: ran the §6 v1, v2 and v3 verification blocks from the repo root in order,
plus a source read of every named file. GOAL.md, source code and Cargo files were NOT modified;
only this report and `QA_REPORT.md` were written.

Statuses: PASS / FAIL / SKIP-MANUAL (AC40–42, AC54–56 per GOAL.md §4 — they require human interaction).

| # | Status | Evidence |
|---|--------|----------|
| 1 (build) | PASS | `cargo build --release` → exit 0 (`Finished 'release' profile [optimized] target(s) in 0.51s`) |
| 2 (lint) | PASS | `cargo clippy --release -- -D warnings` → exit 0 |
| 3 (F2 tests) | PASS | `cargo test` → exit 0, 26 passed. Kind detection: wallpaper.rs:237-260 (`.png .jpg .jpeg .wgsl .mp4 .mov`, uppercase `.PNG`/`.WGSL`, `.gif`/`.txt`/no-ext → None). Config round-trip: config.rs:239-252 asserts exact field names `wallpaper`/`fps`/`paused`. Aspect-fill: wallpaper.rs:263-307 + `layout_fill_center_matches_aspect_fill` wallpaper.rs:335-377 (v3 note satisfied) |
| 4 (F1) | PASS | `grep -rn "kCGDesktopWindowLevel" src/` → window.rs:40,147; `CanJoinAllSpaces\|Stationary\|IgnoresCycle` → window.rs:150-152; `grep -rin "ignoresMouseEvents"` → window.rs:155-157 (`setIgnoresMouseEvents(true)`); per-screen loop: window.rs:106 `NSScreen::screens(mtm)`, :112 `for screen in screens.iter()`, frame per screen :113, `setFrame_display(frame, true)` :158 |
| 5 (F2 shaders) | PASS | `ls wallpapers/*.wgsl \| wc -l` → 3; test `bundled_shaders_parse_with_naga` (wallpaper.rs:312-330) parses every `wallpapers/*.wgsl` with the naga WGSL frontend, asserts ≥3, panics on any error — passes in `cargo test`; naga is dev-dependency only (Cargo.toml:33-34) |
| 6 (F2 video) | PASS | `grep -rn "AVQueuePlayer\|AVPlayerLooper" src/` → video.rs:72-74; muted: `setMuted(true)` + `setVolume(0.0)` video.rs:96-97; layer gravity defaults to aspect-fill (`gravity_for_mode` fallback video.rs:31, applied at creation :80); no wgpu surface for video: video.rs contains zero wgpu references (module doc :5) and window.rs:186-192 video branch creates only `VideoPlayer` |
| 7 (F3) | PASS | tray.rs `build_menu` :64-111: `CheckMenuItem` per library wallpaper (title = file name, checked = active) :72-79, separator :81, `Open Wallpapers Folder` :84, `Pause`/`Resume` toggle :97-102, `FPS: {fps}` toggle :103-108, `Quit` :110; `grep -rn "Open Wallpapers Folder\|Quit" src/` matches |
| 8 (F6) | PASS | `grep -rn "DidChangeScreenParameters" src/` → window.rs:242 (observer registration :220-247); handler window.rs:206-214 forwards `UserEvent::ScreenParametersChanged`; main.rs:617-622 → `setup()` which calls `tear_down()` (main.rs:172, 233-239) then rebuilds from `NSScreen::screens()` (window.rs:106-112) |
| 9 (F5) | PASS | FPS cap: main.rs:732-745 (`interval = 1.0/config.fps`, `ControlFlow::wait_duration`); paused → `ControlFlow::Wait`, no rendering main.rs:727-731; `grep -rn "occlusionState\|OcclusionState" src/` → window.rs:58-63 `is_occluded()`; occluded windows skipped in `render_shaders` main.rs:276-278; video playback gated `set_playing(want && !occluded)` with `want = !paused` main.rs:256-268 |
| 10 (F7 list) | PASS | `./target/release/rustpaper --list` → exit 0; 14 lines, `grep -cvE '^(image\|shader\|video)\t/'` → 0 malformed; 3 `shader\t` lines |
| 11 (F7 bad ext) | PASS | `--wallpaper /tmp/nonexistent.xyzzy` → stderr `error: wallpaper path does not exist: /tmp/nonexistent.xyzzy`, `exit=2` |
| 12 (F7 missing file) | PASS | `--wallpaper /tmp/does_not_exist.wgsl` → stderr `error: wallpaper path does not exist: /tmp/does_not_exist.wgsl`, `exit=2` |
| 13 (F4 seeding) | PASS | `~/Library/Application Support/rustpaper/wallpapers/` contains 14 files incl. `plasma.wgsl`, `waves.wgsl`, `starfield.wgsl`, `sample.png` (≥4); seeding before any CLI mode (main.rs:60) |
| 14 (F5 smoke shader) | PASS | GOAL.md block run verbatim: `SHADER_ALIVE` (alive ≥10 s); `SHADER_AVG_CPU=0.6` < 25 (5 samples, 2 s apart) |
| 15 (F2 smoke image) | PASS | GOAL.md block run verbatim: `IMAGE_ALIVE` (alive ≥10 s with `wallpapers/sample.png`) |
| 16 (F2 smoke video) | PASS | ffmpeg 9.0.2 installed; GOAL.md block run verbatim: `/tmp/rp_test.mp4` generated, `VIDEO_ALIVE` (alive ≥10 s) |
| 17 (F4 persistence) | PASS | GOAL.md block run verbatim (with its exact backup/restore lines): after `rm -f config.json` + 4 s plasma run, config.json = `{"wallpaper": ".../wallpapers/plasma.wgsl", "fps": 30, "paused": false, "layouts": {}}`; relaunch no-args → `RESTORE_ALIVE`; `/tmp/rp_restore.log` contains `active wallpaper: /Users/inter-k/Workspace/rustpaper/wallpapers/plasma.wgsl` (grep -i plasma); qa-bak restored, none left |
| 18 (Accessory) | PASS | `grep -rn "Accessory" src/` → main.rs:102 (`with_activation_policy(ActivationPolicy::Accessory)`), ui.rs:723 |
| 19 (unwrap/expect) | PASS | 31 grep hits, all classified: 26 inside `#[cfg(test)]` blocks (library.rs ≥139, config.rs ≥233, wallpaper.rs ≥232, thumbnails.rs ≥385); the 5 non-test hits each carry `// SAFE:` on the line above — ui.rs:717→718, ui.rs:757→758, window.rs:104→105, video.rs:33→34, video.rs:61→62 |
| 20 (file count v1) | PASS | `find src -name '*.rs' \| wc -l` → 10 ≤ 12 (cap superseded by AC37 per criterion note) |
| 21 (README) | PASS | README.md: build instructions :6-16 (`cargo build --release`, `cargo run --release`); both CLI modes :21-38 (`--list`, `--wallpaper`, no-args, `--ui`); "Adding wallpapers" section :67-78 (drop files into the library folder) |
| 22 (dep subset) | PASS | Cargo.toml deps = §2 base list + v2 additions (egui/egui-winit/egui-wgpu 0.38, rfd 0.18, objc2-core-media, objc2-core-graphics, all 0.3.x objc2 line); `naga = "30"` under `[dev-dependencies]` only (Cargo.toml:33-34) and used solely in the wallpaper.rs test (:312-330). **Judgment note:** `objc2-core-foundation = "0.3.2"` is a direct dep not literally enumerated in §2; it is structurally inherent to the GOAL-justified CGBitmapContext path — `CGContextDrawImage`'s `CGRect` parameter type is defined ONLY in objc2-core-foundation (verified in registry sources: geometry.rs; objc2-core-graphics re-exports only functions using it, not the type), and it is already a transitive dep of objc2-app-kit/av-foundation/core-graphics/core-media/muda/arboard (`cargo tree -i`), so no new crate enters the build. Treated as part of the justified objc2-core-graphics addition; same treatment as the v2 round (required by AC44 regression). Flagged here for visibility. |
| 23 (v2 build) | PASS | `cargo build --release` (v2 block re-run) → exit 0 with egui/egui-winit/egui-wgpu/rfd present |
| 24 (v2 lint) | PASS | `cargo clippy --release -- -D warnings` (v2 block re-run) → exit 0 |
| 25 (v2 single wgpu) | PASS | `grep -c '^name = "wgpu"$' Cargo.lock` → `1`; `cargo tree -i wgpu --depth 0` → exit 0, prints `wgpu v30.0.2` |
| 26 (v2 --ui flag) | PASS | GOAL.md block run verbatim: `UI_ALIVE` (alive ≥10 s); `swift scripts/windows.swift` → `LIBRARY_WINDOW_FOUND` (rustpaper-owned, layer 0, ≥900×600; script matches §7 structure) |
| 27 (Open Library…) | PASS | `grep -rn "Open Library" src/` → tray.rs:92; menu builder inserts `"Open Library…"` right after `Open Wallpapers Folder` (tray.rs:88-95) |
| 28 (search filter) | PASS | `grep -rn "search\|filter" src/` matches; `egui::TextEdit::singleline(&mut self.search)` ui.rs:420; pure case-insensitive substring filter `filter_items` library.rs:45-63; grid uses it ui.rs:465 |
| 29 (kind tabs) | PASS | `grep -rn "\"All\"\|\"Image\"\|\"Shader\"\|\"Video\"" src/` → library.rs:26-29; radio-style `selectable_label` tabs ui.rs:422-432 filtering by kind (library.rs:33-40) |
| 30 (Apply button) | PASS | `grep -rn "Apply" src/` matches; `egui::Button::new("Apply")` ui.rs:706-708 → `UiIntent::Apply` → main.rs:412-430 applies wallpaper AND `config::save` + tray refresh + UI sync |
| 31 (Import) | PASS | `grep -rn "Import\|rfd\|NSOpenPanel" src/` matches; `rfd::FileDialog` filtered to `["png","jpg","jpeg","wgsl","mp4","mov"]` main.rs:568-571; selected file copied into library by `import_file` library.rs:94-137 (unit-tested :198-216) |
| 32 (Refresh) | PASS | `grep -rn "Refresh" src/` matches; `ui.button("Refresh")` ui.rs:458-460 → `refresh_items()` re-reads the library folder ui.rs:209-216 |
| 33 (drag-drop) | PASS | `grep -rn "DroppedFile\|HoveredFile" src/` → ui.rs:284-293; `WindowEvent::DroppedFile` → `UiIntent::ImportDropped` → `import_path` main.rs:461, 578-592 (same copy path as "Import…") |
| 34 (AVAssetImageGenerator) | PASS | `grep -rn "AVAssetImageGenerator" src/` → thumbnails.rs:309,323,336; `generate_video` extracts the first frame at `CMTime::new(0, 1)` (thumbnails.rs:330-336) and saves it as a PNG thumbnail (:376-381) |
| 35 (thumbnail cache) | PASS | After `--ui` ≥10 s: `WALLPAPERS=14 THUMBS=14` (§6 command verbatim) — count matches the 14 supported-extension files in the library folder |
| 36 (v2 idle CPU) | PASS | `UI_AVG_CPU=1.6` < 15 (5 `ps -o %cpu=` samples, 2 s apart, window open + idle); on-demand repaint only: ui.rs:294-302 (no idle spin loop) |
| 37 (v2 file count) | PASS | `find src -name '*.rs' \| wc -l` → 10 ≤ 12 |
| 38 (wgpu downgrade) | PASS | `grep -E '^wgpu = .*"30' Cargo.toml` → `wgpu = "30"`; `grep -E '^naga = .*"30' Cargo.toml` → `naga = "30"`; `grep -A1 '^name = "wgpu"$' Cargo.lock` → `version = "30.0.2"` |
| 39 (v2 unit tests) | PASS | `cargo test` exit 0 incl.: search/filter pure fn tests library.rs:148-177; cache-key pure fn test library.rs:180-195 (+ thumbnails.rs:390-405); import-copy test library.rs:198-216 (copies into temp dir, verifies destination exists) |
| 40 (MANUAL library window) | SKIP-MANUAL | GOAL.md §4: requires human interaction (open window, dock icon, drag-drop, clicks). Automated proxies all pass (AC26 window found, AC28-33 source evidence) but visual/interaction checks are human-only. |
| 41 (MANUAL thumbnails) | SKIP-MANUAL | GOAL.md §4: thumbnails "look correct" is a visual human check. Cache existence/count verified by AC35; per-image correctness needs a human. |
| 42 (MANUAL tray↔window sync) | SKIP-MANUAL | GOAL.md §4: requires human clicks in both UIs. Sync code paths verified by reading (main.rs:400-407, 428-429, 366-367) but the criterion itself is manual. |
| 43 (v2 Dock policy) | PASS | `grep -rn "Regular" src/` → ui.rs:721; `grep -rn "Accessory" src/` → ui.rs:723, main.rs:102; `set_dock_policy(true)` (Regular) on show ui.rs:224-232, `set_dock_policy(false)` (Accessory) on hide ui.rs:234-238; hide-on-close (not exit) ui.rs:279-282 |
| 44 (v3 regression) | PASS | Full v1 block and full v2 block re-run from repo root this round (rows AC1–AC39, AC43 above): every automated criterion that passed before still passes — 0 regressions. AC40–42 and AC54–56 remain SKIP-MANUAL. |
| 45 (layout_uv) | PASS | `grep -rn "fn layout_uv" src/` → wallpaper.rs:187; function read (wallpaper.rs:187-217): pure arithmetic over mode/align/zoom/img+win dims returning `(uv_scale, uv_offset)` — no filesystem, network, GPU or AppKit calls (only pure `aspect_fill`/`Align::anchor`/`clamp`); `grep -rn "layout_uv" src/gpu.rs` → gpu.rs:520,544 — the image bind-group path (`image_uniform_data` → `create_image_bind_group` gpu.rs:546-567) calls it instead of inline fill math |
| 46 (F13 unit tests) | PASS | `cargo test layout_` → exit 0, 9 passed; `grep -rn "fn layout_" src/ \| wc -l` → 11 ≥ 7. Coverage read from test bodies: (a) wallpaper.rs:335-377 fill+center reproduces AC3 both directions; (b) :382-405 fit min-ratio + symmetric letterbox bars; (c) :410-422 stretch `[1,1]/[0,0]` regardless of aspect (align/zoom ignored); (d) :427-458 center 1:1 pad (0.45–0.55 band) + crop; (e) :463-476 tile 10×10, scale > 1; (f) :480-539 non-center align for fill (TL/BR), fit (Bottom), center (TL); (g) :544-590 zoom 2.0 halves UV scale vs 1.0, centered, clamps at 3.0; (h) config.rs:257-279 v2-era JSON w/o `layouts` loads, defaults empty, missing entry → fill/center/1.0/#000000, invalid strings → defaults; (i) config.rs:283-302 round-trip, JSON contains `layouts`/`mode`/`align`/`zoom`/`bg`, equal after deserialize |
| 47 (mode evidence) | PASS | `for m in fill fit stretch center tile; do grep -rq "\"$m\"" src/ \|\| echo "MISSING $m"; done` → prints nothing; `for w in Fill Fit Stretch Center Tile; do grep -rq "$w" src/ui.rs \|\| echo "MISSING $w"; done` → prints nothing. Enum read: `ScaleMode` (wallpaper.rs:64-77) serde renames are exactly `fill`/`fit`/`stretch`/`center`/`tile` with `Fill` as `#[default]` (the Align enum's `"center"` is separate, wallpaper.rs:110); ui.rs:614-631 mode selector offers all five for images |
| 48 (video gravity) | PASS | `grep -rnE "AVLayerVideoGravityResizeAspect([^F]\|$)" src/` → video.rs:29 (Fit); `grep -rnE "AVLayerVideoGravityResize([^A]\|$)" src/` → video.rs:30 (Stretch); `gravity_for_mode` (video.rs:26-35) maps fill→ResizeAspectFill (default, :31), fit→ResizeAspect, stretch→Resize; applied at creation (:80) and live via `set_gravity` (:120-122); v2 hand-fix intact: `setAutoresizingMask` video.rs:87-90 + `setFrame` in `resize_layer` :147-148 (`grep -rn "setFrame\|setAutoresizingMask" src/video.rs` matches) |
| 49 (config layouts) | PASS | `grep -rn "layouts" src/config.rs` matches; `Config.layouts: HashMap<String, Layout>` with `#[serde(default)]` config.rs:119-120; `Layout { mode, align, zoom, bg }` config.rs:50-56 with per-field defaults (Default impl :58-67; lenient custom `Deserialize` :72-108 — unknown mode/align strings → `from_config_str` fallbacks wallpaper.rs:82-94/125-141, wrong JSON types → defaults); `load()` never errors on bad config (config.rs:162-179); `save()` serializes the whole Config incl. layouts atomically (config.rs:195-207) |
| 50 (F14 UI section) | PASS | `grep -rn "Layout" src/ui.rs` and `grep -rn "Reset" src/ui.rs` both match; `draw_right_panel` (ui.rs:571-709) read: metadata :576-594 → **Layout section :595-704** → Apply :705-708. Section has mode selector :612-631, 3×3 alignment grid :634-661, zoom slider 100–300 % :664-676, sRGB color picker :679-692, Reset :695-698. Video: only Fill/Fit/Stretch enabled :621-622, align/zoom/bg wrapped in `add_enabled_ui(is_image)` :634/:665/:683 (disabled, not hidden). Shader: section gated by `if let Some(Kind::Image) \| Some(Kind::Video) = kind` :601 → not drawn |
| 51 (uniforms + bg + tile) | PASS | `grep -rn "bg: vec4<f32>" src/gpu.rs` → gpu.rs:22; `ImageUniforms` = uv_scale vec2 @0, uv_offset vec2 @8, bg vec4 @16 (gpu.rs:19-23); buffer is 32 bytes (gpu.rs:563 `size: 32`; packing gpu.rs:530-539, bg from `#rrggbb` via `parse_bg` :529); `fs_main` returns `uniforms.bg` when texture UV outside [0,1] (gpu.rs:54-56); Tile = separate fragment entry `fs_tile` using `fract(uv)` (gpu.rs:62-66; `grep -rn "Repeat\|fract" src/gpu.rs` matches) with per-draw pipeline selection via the `tile` flag (gpu.rs:589, 607, 643-651) → the tile path never hits the bg branch |
| 52 (live apply, no re-decode) | PASS | `set_layout` (main.rs:470-515) read: updates `config.layouts` + `config::save` immediately (:471-476); active image → `gpu.update_image_layout` (:490-495) which ONLY rewrites the UV/bg uniform buffer + tile flag (`queue.write_buffer`, gpu.rs:598-609) then re-renders once (:501) — no `image::open`, no texture re-upload (`ensure_image` early-returns when the texture exists, gpu.rs:326-328, and is not called on this path); active video → `video.set_gravity` (:503-510) = `setVideoGravity` only (video.rs:120-122). Visual confirmation is MANUAL AC54–55. |
| 53 (fit persists) | PASS | GOAL.md v3 block run verbatim (exact backup/restore lines, same absolute path for `wallpaper` field and `layouts` key): `FIT_ALIVE` and `FIT_PERSISTED` both printed; `config.json.qa-bak` restored by the block, none left behind |
| 54 (MANUAL image layout) | SKIP-MANUAL | GOAL.md §4: nine-step visual interaction sequence (mode switching, alignment, zoom, bg color, Reset, persistence across relaunch) requires a human at the GUI. Code paths verified by AC50/AC52 reading. |
| 55 (MANUAL video layout) | SKIP-MANUAL | GOAL.md §4: import/apply a video and observe live reframe + disabled controls — human interaction. Code paths verified by AC48/AC50 reading. |
| 56 (MANUAL shader no layout) | SKIP-MANUAL | GOAL.md §4: visual confirmation that selecting plasma.wgsl shows no Layout section — human check. Code gate verified at ui.rs:601 (section drawn only for Image/Video kinds). |

## Notes

1. **AC22 judgment call** (only borderline item): `objc2-core-foundation` is a direct dependency
   not literally enumerated in GOAL.md §2. It is structurally inherent to the GOAL-justified
   "read the returned CGImage pixels via a CGBitmapContext" addition: `CGContextDrawImage`'s
   `CGRect`/`CGPoint`/`CGSize` parameter types are defined only in objc2-core-foundation (verified
   in the crate registry sources), the crate is already in the build graph as a transitive dep of
   six other crates (`cargo tree -i objc2-core-foundation`), and it is on the same 0.3.x objc2 line
   §2 mandates. Marked PASS with this note for orchestrator visibility; identical treatment was
   given in the v2 round, and AC44 requires previously-passing criteria to keep passing (the v3
   round adds zero new crates per §2).
2. **User config.json preservation**: every GOAL.md block that writes/deletes
   `~/Library/Application Support/rustpaper/config.json` (AC17, AC53) was run with its exact
   `cp → config.json.qa-bak` / restore lines. The runtime smokes (AC14–16) inherently rewrite the
   config when applying wallpapers (GOAL's own v1 block ordering does this), so after all blocks a
   pristine snapshot taken before QA started was restored as the final state; the user's config
   (corgi-in-the-sun.3840x2160.mp4, fps 60, paused false) is byte-identical to its pre-QA content.
   No `config.json.qa-bak` exists anywhere under the app-support directory (verified with `find`).
3. **Process cleanup**: `pkill -f 'target/release/rustpaper'` run per GOAL.md; `pgrep` confirms no
   rustpaper processes left running.
4. **Repo hygiene**: no source file, GOAL.md, Cargo.toml/lock or README was modified by QA
   (`git status` matches the pre-QA state); the only files written are this report and its copy
   at `QA_REPORT.md`.

## Summary

- Criteria checked: 56 (AC1–AC56)
- **PASS: 50** — AC1–AC39, AC43–AC53
- **FAIL: 0**
- **SKIP-MANUAL: 6** — AC40, AC41, AC42, AC54, AC55, AC56 (GOAL.md §4 designates these as requiring human interaction)
- Test suite: 26 unit tests, all passing (`cargo test`), incl. 9 `layout_*` tests and the naga WGSL validation test.

VERDICT: PASS