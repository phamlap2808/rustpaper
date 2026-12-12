You are the ORCHESTRATOR for project `rustpaper` (v4). Work ONLY in the current directory.
This step = PHASE 1 only. Do NOT write code. Do NOT spawn subagents yet.

v3 is done (QA_REPORT.v3.round1.md: PASS). Read GOAL.md and skim src/ (thumbnails.rs already renders shader frames offscreen and extracts video first frames; gpu.rs/wallpaper.rs have layout_uv).

## PHASE 1 — Extend GOAL.md for v4: lock / login screen picture
Update GOAL.md in place. Keep every v1–v3 criterion as a regression check. Every new line must be objectively checkable.

### Background (put the essentials in GOAL.md §7)
rustpaper draws its own windows above the desktop, so macOS's real desktop picture is untouched — and on macOS 14+ the lock screen and the login window (after logout / fast user switch) show the user's real desktop picture. So "change the login screen" = set the real desktop picture of every screen with `NSWorkspace.sharedWorkspace().setDesktopImageURL_forScreen_options_error` (no admin rights needed).

### F15 Lock / login screen picture
- Library window, right panel: a button **"Set as Lock Screen"** for the selected wallpaper (any kind), plus a checkbox **"Keep lock screen in sync"** (persisted in config.json as `"lock_sync": bool`, default false) — when on, every Apply also updates the lock screen.
- Tray menu: item **"Set Current as Lock Screen"**.
- What gets set, per kind:
  - image → a PNG rendered at each screen's pixel size with the wallpaper's current layout (F13) applied, so the lock screen looks like the live wallpaper (not just the raw file);
  - shader → one frame rendered offscreen at screen pixel size (time = 1.0);
  - video → the first frame (`AVAssetImageGenerator`), aspect-fill to screen size.
- Rendered files go to `~/Library/Application Support/rustpaper/lockscreen/<screen-index>-<hash>.png`; a new file name each time (macOS caches by URL), older files for that screen are deleted after a successful set.
- `--set-lockscreen <path>` CLI: renders + sets for all screens, prints one line per screen `screen <i>\t<png path>` to stdout, exits 0; exits 2 with a stderr message for unsupported extensions or missing files (same rules as `--wallpaper`).
- `--get-lockscreen` CLI: prints the current desktop picture URL of each screen (`NSWorkspace.desktopImageURLForScreen`) as `screen <i>\t<path>` and exits 0 — QA uses it to verify.
- Errors from NSWorkspace are shown in the UI (a red label) / stderr, never a crash.

### Must-haves for GOAL.md
- Unit tests (prefix `lockscreen_`): output file naming (stable per screen, changes when content changes), old-file cleanup picks the right files, `lock_sync` config backward-compat (v3 JSON without it parses → false).
- QA must not leave the user's real desktop picture changed: before any runtime check, save `--get-lockscreen` output; after, restore each screen with `osascript` or `--set-lockscreen` on the saved originals (write the exact commands in §6). Also back up/restore config.json like v3 does.
- Runtime criteria: `--set-lockscreen wallpapers/sample.png` exits 0 and prints one line per screen; each printed PNG exists and has the screen's pixel size (`sips -g pixelWidth -g pixelHeight`); `--get-lockscreen` afterwards prints those same paths; same for `plasma.wgsl`; bad extension → exit 2.
- grep evidence: `setDesktopImageURL`, `desktopImageURLForScreen`, "Set as Lock Screen", "Keep lock screen in sync", "Set Current as Lock Screen", `lock_sync`.
- MANUAL items with exact steps: lock the screen (Ctrl-Cmd-Q) and see the picture for an image with Fit layout, a shader, a video; turn on sync, Apply another wallpaper, lock again.
- Allowed crates: no new ones unless justified (objc2-app-kit already has NSWorkspace; enable its feature if needed).

### Non-goals (v4)
Animated lock screen; FileVault pre-boot login screen (it needs admin rights and writes under /Library — out of scope); changing other users' login pictures; per-Space pictures.

When done: re-read GOAL.md once, fix anything not verifiable, print the v4 acceptance-criteria list, and STOP. Wait for my review before Phase 2.
