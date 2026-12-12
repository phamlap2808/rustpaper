# QA_REPORT.v2.round1.md — rustpaper v2 verification (round 1)

QA verified rustpaper v2 against the frozen GOAL.md (v2, AC1–AC43) by running the §6 v1 + v2
verification blocks and reading source. Workdir: `/Users/inter-k/Workspace/rustpaper`.
Binary built with `cargo build --release` before all runtime smokes. All rustpaper processes
started by QA were killed (`pkill -f 'target/release/rustpaper'`; final `pgrep` → NONE_RUNNING).
`git status` shows uncommitted v2 work on top of aacbdf5 — expected, not a violation.

Verdict key: PASS / FAIL / SKIP (SKIP-MANUAL per GOAL §4; SKIP with reason where GOAL allows).

| criterion # | verdict | evidence (command + output tail, or file:line) |
|---|---|---|
| 1 (build) | PASS | `cargo build --release` → exit 0 ("Finished `release` profile [optimized]") |
| 2 (lint) | PASS | `cargo clippy --release -- -D warnings` → exit 0, no warnings |
| 3 (F2 tests) | PASS | `cargo test` → "17 passed; 0 failed". Kind detection: `wallpaper.rs:63-90` (.png/.jpg/.jpeg/.wgsl/.mp4/.mov, uppercase `.PNG`/`.WGSL`, `.gif`/`.txt`/no-ext → None). Config round-trip w/ exact field names: `config.rs:156-170` asserts `"wallpaper"`,`"fps"`,`"paused"` in JSON. Aspect-fill: `wallpaper.rs:92-119` (1920×1080 in 1000×1000 → height-driven, h-centering; 1000×1000 in 1920×1080 → width-driven, v-centering) |
| 4 (F1) | PASS | `grep -rn "kCGDesktopWindowLevel" src/` → window.rs:39,145; `CanJoinAllSpaces\|Stationary\|IgnoresCycle` → window.rs:148-150; GOAL's exact `grep -rin "ignoresMouseEvents" src/` → window.rs:153,155 (real call `setIgnoresMouseEvents(true)`). `window.rs:110-160`: loop over `NSScreen::screens()`, one borderless window per screen, `setFrame_display(frame, true)` = screen frame. (All-lowercase grep `ignoresmousevents` only matches a comment; GOAL §6 itself notes the typo fix — used GOAL's corrected spelling.) |
| 5 (F2 shaders) | PASS | `ls wallpapers/*.wgsl \| wc -l` → 3 (plasma, waves, starfield). Test `bundled_shaders_parse_with_naga` (wallpaper.rs:125-143) reads every `wallpapers/*.wgsl`, `naga::front::wgsl::parse_str` each, panics on error; passes in `cargo test` |
| 6 (F2 video) | PASS | `grep -rn "AVQueuePlayer\|AVPlayerLooper" src/` → video.rs:14-15,21,25. video.rs:69-77 `setMuted(true)` + `setVolume(0.0)`; :57-60 `AVLayerVideoGravityResizeAspectFill`. No wgpu surface: `grep wgpu src/video.rs` → only a doc comment; window.rs:172-178 Kind::Video branch creates `VideoPlayer` and leaves `surface: None` |
| 7 (F3) | PASS | Read `src/tray.rs:64-112`: CheckMenuItem per library file (title = file name, `checked = path == active`), separator, `Open Wallpapers Folder` (:84), `Open Library…` (:92), Pause/Resume toggle (:98), `FPS: {fps}` toggle (:105), `Quit` (:110). `grep -rn "Open Wallpapers Folder\|Quit" src/` → tray.rs:84,110 |
| 8 (F6) | PASS | `grep -rn "DidChangeScreenParameters" src/` → window.rs:195-238 (observer → proxy event), main.rs:43. Handler: main.rs:554-558 `ScreenParametersChanged` → `setup()` which calls `tear_down()` (main.rs:229-235, drains+drops windows) then rebuilds from current `NSScreen::screens()` |
| 9 (F5) | PASS | FPS cap: main.rs:660-673 `next_frame` + `wait_duration(1/fps)`. Paused: main.rs:655-658 `ControlFlow::Wait`, no render. `grep -rn "occlusionState\|OcclusionState" src/` → window.rs:55-61 `is_occluded()`; gates shader render (main.rs:249-251 `if w.is_occluded() { continue; }`) and video playback (main.rs:242 `video.set_playing(want && !occluded)`) |
| 10 (F7 list) | PASS | `./target/release/rustpaper --list` → exit 0; 4 lines all `^(image\|shader\|video)\t/` (abs paths); 3 `shader\t` lines present |
| 11 (bad ext) | PASS | `--wallpaper /tmp/nonexistent.xyzzy` → stderr `error: wallpaper path does not exist`, `exit=2` |
| 12 (missing file) | PASS | `--wallpaper /tmp/does_not_exist.wgsl` → stderr `error: …`, `exit=2` |
| 13 (seeding) | PASS | `ls "$HOME/Library/Application Support/rustpaper/wallpapers"` → plasma.wgsl, sample.png, starfield.wgsl, waves.wgsl (4 files, all required samples) |
| 14 (shader smoke) | PASS | `SHADER_ALIVE` after 10 s; `SHADER_AVG_CPU=3.7` (< 25) from 5× `ps -o %cpu=` samples 2 s apart |
| 15 (image smoke) | PASS | `IMAGE_ALIVE` after 10 s with `--wallpaper wallpapers/sample.png` |
| 16 (video smoke) | PASS | ffmpeg IS installed (`/opt/homebrew/bin/ffmpeg`), so ran (not skipped): generated /tmp/rp_test.mp4 via GOAL's lavfi command; `VIDEO_ALIVE` after 10 s |
| 17 (persistence) | PASS | After `rm -f config.json` + 4 s run of `--wallpaper …/plasma.wgsl`: config.json = `{"wallpaper": ".../wallpapers/plasma.wgsl", "fps": 30, "paused": false}`. Relaunch no-args → `RESTORE_ALIVE`; `/tmp/rp_restore.log` grep plasma → `INFO rustpaper] active wallpaper: /Users/inter-k/Workspace/rustpaper/wallpapers/plasma.wgsl` |
| 18 (Accessory) | PASS | `grep -rn "Accessory" src/` → main.rs:102 `with_activation_policy(ActivationPolicy::Accessory)`, ui.rs:586 |
| 19 (unwrap/expect) | PASS | 27 hits from `grep -rn "unwrap()\|expect(" src/`; QA read every hit: all in library.rs/config.rs/wallpaper.rs/thumbnails.rs fall inside `#[cfg(test)]` blocks (cfg(test) at library.rs:139, config.rs:151, wallpaper.rs:59, thumbnails.rs:385 — all hits are past those lines); the 6 non-test hits (ui.rs:581,621; window.rs:103; video.rs:35,57) each carry a `// SAFE:` comment on the line above |
| 20 (≤8 .rs files) | PASS | `find src -name '*.rs' \| wc -l` → 10. Stale v1 line: per orchestrator ruling, AC20's ≤8 is superseded by §2/AC37's v2 cap of 12; 10 ≤ 12 → PASS with this note |
| 21 (README) | PASS | Read README.md: Build section (`cargo build --release`, `cargo run --release`), Usage section with both CLI modes (`--list`, `--wallpaper`, bare, `--ui`), "Adding wallpapers" section (drop files into `~/Library/Application Support/rustpaper/wallpapers/`) |
| 22 (dep subset) | PASS* | `cat Cargo.toml`: all deps on §2 list + v2 additions (egui/egui-winit/egui-wgpu/rfd, objc2-core-media, objc2-core-graphics), naga `30` under `[dev-dependencies]` only and used only in tests (grep: naga appears solely in wallpaper.rs `#[cfg(test)]`). *Judgment note: `objc2-core-foundation = "0.3.2"` is a direct dep NOT literally listed in §2. It is used at thumbnails.rs:310 (`CGPoint, CGRect, CGSize`) — required because the GOAL-justified "read CGImage pixels via CGBitmapContext" path calls `CGContextDrawImage(_, rect: CGRect, _)`, and CGRect/CGPoint/CGSize are defined ONLY in objc2-core-foundation (verified: no allowed crate re-exports them; it is already a transitive dep of objc2-core-graphics, so no new crate enters the build). Treated as structurally inherent to the justified addition; flagged here for orchestrator visibility. Same 0.3.x line §2 mandates |
| 23 (v2 build) | PASS | `cargo build --release` with egui/egui-winit/egui-wgpu/rfd → exit 0 |
| 24 (v2 lint) | PASS | `cargo clippy --release -- -D warnings` → exit 0 |
| 25 (single wgpu) | PASS | `grep -c '^name = "wgpu"$' Cargo.lock` → `1`; `cargo tree -i wgpu --depth 0` → exit 0, prints `wgpu v30.0.2` |
| 26 (--ui + window) | PASS | `--ui` → `UI_ALIVE` after 10 s; `swift scripts/windows.swift` → `LIBRARY_WINDOW_FOUND`. Read scripts/windows.swift first: matches GOAL §7 spec exactly (filters owner=="rustpaper", layer==0, Width≥900, Height≥600 via CGWindowListCopyWindowInfo; prints LIBRARY_WINDOW_FOUND) — trusted |
| 27 (Open Library…) | PASS | `grep -rn "Open Library" src/` → tray.rs:92; read tray.rs:88-95: `MenuItem::with_id("open_library", "Open Library…", …)` appended right after "Open Wallpapers Folder" |
| 28 (search filter) | PASS | `grep -rn "search\|filter" src/` → ui.rs:67,406 (`TextEdit::singleline(&mut self.search)`), library.rs:45-60 `filter_items` lowercases needle + file name (case-insensitive substring); test `filter_by_search_substring_case_insensitive` passes |
| 29 (kind tabs) | PASS | `grep` → library.rs:26-29 (`"All"/"Image"/"Shader"/"Video"`); ui.rs:415 `ui.selectable_label(active, filter.label())` radio-style tabs, default `KindFilter::All` (ui.rs:148) |
| 30 (Apply) | PASS | ui.rs:569 `egui::Button::new("Apply")` → `UiIntent::Apply` → main.rs:401-418: sets `config.wallpaper`, `config::save` (persists), re-setup, `refresh_tray()` + `sync_library_ui()` |
| 31 (Import) | PASS | `grep -rn "Import\|rfd\|NSOpenPanel" src/` → main.rs:505-508 `rfd::FileDialog::new().add_filter("Wallpapers", &["png","jpg","jpeg","wgsl","mp4","mov"])`; library.rs:94-120 `import_file` copies into library (collision-safe naming); ui.rs:441 "Import…" button |
| 32 (Refresh) | PASS | ui.rs:444 `ui.button("Refresh")` → `UiIntent::Refresh` → main.rs:443-448 `lib.refresh_items()` re-reads library folder |
| 33 (drag-drop) | PASS | `grep -rn "DroppedFile\|HoveredFile" src/` → ui.rs:270-277: `WindowEvent::DroppedFile(path)` → `UiIntent::ImportDropped` → main.rs:450 `import_path` (same copy path as "Import…"); HoveredFile acknowledged |
| 34 (AVAssetImageGenerator) | PASS | `grep -rn "AVAssetImageGenerator" src/` → thumbnails.rs:309-336: `initWithAsset`, `copyCGImageAtTime_actualTime_error(CMTime::new(0,1), …)` = first frame, rasterized via CGBitmapContext → PNG |
| 35 (thumb cache) | PASS | After `--ui` ≥10 s: `WALLPAPERS=4 THUMBS=4` in `~/Library/Application Support/rustpaper/thumbs/` (4 hashed .png files) — count matches library |
| 36 (idle CPU) | PASS | With library window open + idle: `UI_AVG_CPU=3.3` (< 15) from 5× `ps -o %cpu=` samples 2 s apart. On-demand repaint confirmed in source: ui.rs:216,235 `request_repaint`; no per-frame egui redraw |
| 37 (≤12 .rs files) | PASS | `find src -name '*.rs' \| wc -l` → 10 ≤ 12 |
| 38 (wgpu downgrade) | PASS | `grep -E '^wgpu = .*"30' Cargo.toml` → `wgpu = "30"`; `grep -A1 '^name = "wgpu"$' Cargo.lock` → `version = "30.0.2"`; `grep -E '^naga = .*"30' Cargo.toml` → `naga = "30"` (under `[dev-dependencies]`) |
| 39 (v2 unit tests) | PASS | `cargo test` → 17 passed, incl.: search/filter `library::tests::filter_by_search_substring_case_insensitive` + `filter_by_kind_and_search_combined` (pure fn on (kind,path) pairs); cache key `library::tests::cache_key_is_stable_and_mtime_sensitive` + `thumbnails::tests::cache_path_matches_library_cache_key` ((path,mtime)→filename); import copy `library::tests::import_copies_file_into_destination` (copies into temp dir, verifies dest exists + content) |
| 40 (MANUAL library UX) | SKIP-MANUAL | Requires human at keyboard (per GOAL §4/§6: QA marks SKIP-MANUAL, not PASS) |
| 41 (MANUAL thumbnails) | SKIP-MANUAL | Requires human visual inspection |
| 42 (MANUAL tray↔window sync) | SKIP-MANUAL | Requires human interaction |
| 43 (Dock policy) | PASS | `grep -rn "Regular" src/` → ui.rs:208,584; `grep -rn "Accessory" src/` → ui.rs:576,586, main.rs:102. Read ui.rs:208-224,576-589: `show()` → `set_dock_policy(true)` → `NSApplicationActivationPolicyRegular`; `hide()` (CloseRequested, ui.rs:265-267) → `set_dock_policy(false)` → Accessory; launch without --ui = Accessory (main.rs:102) |

## Notes / judgment calls

1. **AC20**: count is 10 (> v1's 8). Marked PASS per the orchestrator ruling that AC20 is a stale
   v1 line and the effective v2 cap (§2, AC37) is 12.
2. **AC22**: `objc2-core-foundation` is a direct dependency not literally enumerated in §2. QA
   verified it is structurally unavoidable for the GOAL-justified CGBitmapContext video-thumbnail
   path (CGRect/CGPoint/CGSize exist only there; no allowed crate re-exports them) and was already
   a transitive dependency of objc2-core-graphics — no new crate enters the build graph. Marked
   PASS with this note; orchestrator may overrule.
3. **AC4 grep**: the literal all-lowercase pattern `ignoresmousevents` matches only a code comment;
   GOAL §6 itself flags the typo ("fix typo: missing 'e'") and the corrected pattern
   `ignoresMouseEvents` matches the real call at window.rs:155. Ran GOAL's corrected command.
4. **AC16**: ffmpeg present, so the smoke ran rather than being skipped.
5. All runtime processes killed; `pgrep -fl 'target/release/rustpaper'` → none. QA modified no
   source/GOAL files (git status identical before/after QA runs).

## Result

40 PASS, 3 SKIP-MANUAL (AC40–42, allowed), 0 FAIL, 0 disallowed SKIP.

VERDICT: PASS