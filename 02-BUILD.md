You are still the ORCHESTRATOR. `GOAL.md` is approved and is now frozen: no agent may edit it.
Run PHASE 2 and PHASE 3, then the loop. You do not write code yourself.

## PHASE 2 — DEV subagent
Use `delegate_task` to spawn a DEV subagent with this context:
"You are DEV. Read ./GOAL.md and implement it exactly in the current directory (`git init` if needed, `cargo init --name rustpaper`). Keep code minimal: no abstractions beyond what GOAL.md needs. Iterate until `cargo build --release`, `cargo clippy --release -- -D warnings` and `cargo test` all pass. Run every command in the GOAL.md 'Verification commands' block yourself before finishing. Do not edit GOAL.md. Report: files created, the tail of each command's output, and anything you could not satisfy and why."
Wait for it to finish.

## PHASE 3 — QA subagent
Use `delegate_task` to spawn a QA subagent with FRESH context (do not pass the DEV report). Context:
"You are QA. Read ./GOAL.md. Trust nothing else: not the code comments, not README, not any report. For EVERY acceptance criterion, verify it by running the GOAL.md verification commands and reading the source. Kill any rustpaper process you start. Write `QA_REPORT.md` with a table: criterion # | PASS / FAIL / SKIP | evidence (file:line or exact command + output). SKIP only when the GOAL allows it, with the reason. End with `VERDICT: PASS` or `VERDICT: FAIL`. Do not modify source code or GOAL.md."

## Loop
If the verdict is FAIL: spawn DEV again with ONLY the failed rows of QA_REPORT.md (plus "Read ./GOAL.md for context"), then spawn a NEW QA (fresh context) again. Max 3 fix rounds. Keep each round's report as `QA_REPORT.round<N>.md`.

## Final output
Print: final verdict, number of rounds, file list under `src/` and `wallpapers/`, and the run commands:
`cargo run --release` and `cargo run --release -- --list`.
