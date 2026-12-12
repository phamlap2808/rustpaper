The v2 DEV subagent died at 11:22 and again at 11:40 (before writing any file) because the provider went down (HTTP 502), not because of the task. The provider is back.

State on disk: wgpu/naga are already downgraded to 30 and egui/egui-winit/egui-wgpu 0.38 are in Cargo.toml; `cargo build --release` passes. NO v2 source module exists yet: the previous DEV spent ~70 minutes and 126 tool calls only reading crate sources and never wrote a file.

Re-dispatch DEV (PHASE 2 of 02-BUILD.md, same context as in 05-GO-V2.md) and add to its context:
- "API research is DONE. Your first action is to skim the previous DEV trace at /Users/inter-k/.hermes/cache/delegation/live/deleg_a0bd37f5/task-0.log (it contains every egui 0.38 / egui-wgpu 0.38 / wgpu 30 / AVAssetImageGenerator signature you need) — max 5 tool calls on it. Then WRITE CODE."
- "Budget: at most 10 more tool calls reading crate sources in total. After that, let the compiler tell you what is wrong: write the module, run `cargo build`, fix errors, repeat."
- "The provider crashes on very long generations. Keep every single write_file/patch under ~250 lines: create a module as a small skeleton first, `cargo build`, then grow it with further small patches."
- "Order: (1) src/library.rs pure logic + unit tests (search/filter, cache key, import copy) → cargo test; (2) thumbnails; (3) egui library window wired into the existing winit loop; (4) tray 'Open Library…', --ui, Dock policy, drag-drop, Refresh; (5) scripts/windows.swift. `cargo build` after each step."

Then continue with PHASE 3 and the loop exactly as 05-GO-V2.md says. If a subagent fails with HTTP 5xx, wait 60 s and re-dispatch (max 3).
