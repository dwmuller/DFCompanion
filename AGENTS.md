# AGENTS.md

DFCompanion is a Dwarf Fortress AI companion: a Rust/axum local web server with a
server-rendered HTMX/Askama UI, a DFHack Lua bridge (`lua/scripts_modinstalled`),
and a Windows WebView2 window crate (`crates/dfcompanion-window`). Only x64 Windows
is tested.

`opencode.json` loads `.github/copilot-instructions.md` and
`.github/instructions/*.instructions.md`; this file only adds details those do not
cover.

## Commands

Agent shell: OpenCode's shell tool runs Git Bash on Windows, not PowerShell. The
`.\tools\...` and `&` spellings in this and other instruction files are for a
PowerShell terminal. From the agent shell, use forward slashes, run project
scripts as `pwsh -NoProfile -File tools/<name>.ps1 <args>`, and call DFHack
as `"$DFHACK_INSTALL_DIR/hack/dfhack-run.exe"`. `$dfhack` and `$root` in the Lua
fixture command are placeholders.

- Build: `cargo build` (or `cargo build --release`). Windows locks a running
  `.exe`, so do not rebuild over a running instance's target directory.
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
  `--port`, it binds an OS-assigned port and prints the URL.
  `--no-window` runs headless; `--research kb` live-loads `kb/articles`.

## Local setup

- `DF_INSTALL_DIR` and `DFHACK_INSTALL_DIR` are user environment variables shared
  by every worktree. Set them once with
  `.\tools\Set-DFInstallPaths.ps1 -DfInstallDir <df-root> -DfhackInstallDir <dfhack-root>`,
  then restart terminals, VS Code and MCP servers. Tools that resolve DF/DFHack
  paths and the committed `.luarc.json` read these variables.

## Architecture and gotchas

- `BUILDING.md` contains stale claims (for example vendor asset paths). Prefer `src/main.rs`, `src/web.rs`, scripts, and tests when docs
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
