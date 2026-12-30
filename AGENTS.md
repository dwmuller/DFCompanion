# AGENTS.md

DFCompanion is a Dwarf Fortress AI companion: a Rust/axum local web server with a
server-rendered HTMX/Askama UI, a DFHack Lua bridge (`lua/scripts_modinstalled`),
and a Windows WebView2 window crate (`crates/dfcompanion-window`). Only x64 Windows
is tested.

`opencode.json` loads `.github/copilot-instructions.md` and
`.github/instructions/*.instructions.md`; this file only adds details those do not
cover.

## Commands

- Build: `cargo build` (or `cargo build --release`). For playtest builds use a
  separate target dir such as `cargo build --target-dir target\playtest`; Windows locks
  a running `.exe`, so do not rebuild over a running instance's target dir.
- `cargo test` is single-threaded via `.cargo/config.toml` (`RUST_TEST_THREADS=1`);
  leave it set because tracing callsite interest is process-global. Focus a test with a
  filter argument, e.g. `cargo test --lib should_... -- --nocapture`.
- Live-game tests: `.\tools\Start-LiveTests.ps1 -Filter <name>` wraps the ignored live
  suite (single-threaded, offline). Do not install/reload Lua while it runs.
- Lua fixtures (`tests\lua\*.lua`): run inside DFHack's Lua environment with the repo
  root as the first argument; no loaded fortress or installed mod is required:
  `& "$dfhack\hack\dfhack-run.exe" lua "local f=assert(loadfile([[$root\tests\lua\unit_relations.lua]])); f([[$root]])"`
- Web script tests (Node.js; normal builds do not need Node or pnpm):
  `node --test .\tools\tests\chat-draft.tests.js .\tools\tests\preferences.tests.js .\tools\tests\management.tests.js .\tools\tests\fortress-settings.tests.js`
- PowerShell tests (no game or provider needed): `.\tools\tests\analyze-telemetry.tests.ps1`
  and `.\tools\tests\dfcompanion-mcp.tests.ps1`.
- Run the server: `.\target\debug\dfcompanion.exe [--no-window] [--port N]`. Without
  `--port`, it binds an OS-assigned port (not 3000, despite docs) and prints the URL.
  `--no-window` runs headless; `--research kb` live-loads `kb/articles`.

## Worktrees and local setup

- `.dfcompanion.local.json` and `.luarc.json` are git-ignored and per-worktree. In a
  fresh worktree, run
  `.\tools\Update-WorkspaceSettings.ps1 -DfInstallDir <df-root> -DfhackInstallDir <dfhack-root>`
  before using tools that resolve DF/DFHack paths.

## Architecture and gotchas

- `BUILDING.md` and `README.md` contain stale claims (for example the default port and
  vendor asset paths). Prefer `src/main.rs`, `src/web.rs`, scripts, and tests when docs
  disagree.
- Entrypoint: `src/main.rs` runs async backend startup (`rt.block_on`), then a
  synchronous Wry window on the main thread, then async shutdown; `--no-window` skips
  the window. `main` is the only consumer of the `dfcompanion` library; keep items
  private unless they cross that boundary.
- `CompanionApp`/`ChatSession` is an event-driven worker state machine returning
  `ChatEffect`s; never block the worker on AI work. Game state comes from two-second
  DFHack polling; the Lua plugin is passive.
- Most game RPCs take the ephemeral fortress session ID as their first argument and
  reject stale sessions.
- Web: Askama templates in `src/web/templates` (`askama.toml`) compile into the binary;
  static JS/CSS is in `src/web/static`.
- Localhost/security details not in the loaded instructions: validate the exact
  Host/Origin on requests; keep prompts, notes, game/tool payloads, URLs, keys, and
  provider error bodies out of routine telemetry.
- Knowledge base: `kb/articles/*.md` uses TOML front matter between `+++` lines; the
  filename stem is the article ID (no `id` field, lowercase ASCII/hyphens, <=80 bytes).
  A newly bundled article also needs an `include_str!` entry in `BUNDLED` in
  `src/knowledge.rs`.
- There are no CI workflows; run the relevant local verification.
