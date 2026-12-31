---
description: Format, check, lint and test the project
agent: build
---
Verify the current changes, following the project's Rust verification steps:
`cargo fmt`, `cargo check`, `cargo clippy`, then `cargo test`. Also run the web
script tests if anything under `src/web/static` or `tools/tests` changed, and the
PowerShell tests if any `.ps1` file changed. Do not run live-game tests.

Report what passed, what failed, and anything you changed to fix it.

$ARGUMENTS
