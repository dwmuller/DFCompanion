# Building DFCompanion

This guide covers developer setup and local builds. User-oriented setup, Lua
usage, AI-provider plans, and model suggestions are in [README.md](./README.md).

## Windows prerequisites

The companion service is written in Rust and built with Cargo. PowerShell 7
scripts configure DF/DFHack paths for development, and DFCompanion installs its
embedded DFHack Lua files itself. Some native Cargo dependencies can require
CMake in certain build configurations.

Install:

- Git
- PowerShell 7
- Rust stable through [rustup](https://rustup.rs/), with either the MSVC or GNU
  Windows toolchain described below
- Dwarf Fortress and DFHack (tested with Dwarf Fortress 53.18 and DFHack 53.18-r1)

Optional: [pnpm](https://pnpm.io/) (for example `winget install pnpm.pnpm`),
only to update the vendored web UI libraries; see [Web UI
libraries](#web-ui-libraries).

### Rust toolchain choice

Both `x86_64-pc-windows-msvc` and `x86_64-pc-windows-gnu` work on 64-bit
Windows. Rust's [Windows toolchain
guide](https://rust-lang.github.io/rustup/installation/windows.html) explains
their ABI and native dependency requirements.

- **MSVC** is the default and is preferable for interoperability with native
  libraries built by Visual Studio. It uses Microsoft's linker and libraries,
  so install the C++ build tools and Windows SDK through Visual Studio Build
  Tools. Run builds from a Visual Studio Developer PowerShell or another
  environment where those tools can be found.
- **GNU** is an alternative if you do not need Visual Studio library
  interoperability and want a lighter basic setup without MSVC. It is the
  natural choice for native libraries built with MinGW. Rust provides enough
  for basic use, but dependencies that compile native code may still require
  a complete [MSYS2/MinGW-w64](https://www.msys2.org/) C toolchain.

Because of current (as of December 2026) limitations in VSCode's still-evolving
agent framework, it is *much* easier to use the GNU tools if you want to use
agent sandboxing. The MSVC tools break in the sandboxed environment, and the
workaround is ugly.

To select the GNU toolchain as your default, or switch back to MSVC:

```powershell
rustup default stable-x86_64-pc-windows-gnu
# Or:
rustup default stable-x86_64-pc-windows-msvc
rustup show active-toolchain
```

Changing the default affects other Rust projects too; a directory override or
`rust-toolchain.toml` can select a different toolchain. VS Code, MCP servers, and terminals
inherit their own environments, so restart them after changing PATH. If the
GNU linker reports missing startup objects or libraries, check for an incomplete
or conflicting GCC earlier on PATH before installing or selecting MinGW-w64.

### GNU build tools

With Rust 1.100.1, a clean GNU build can fail with `dlltool.exe: program not
found`. Rust's bundled `dlltool.exe` is not sufficient: it also needs an
assembler, which the bundled tools do not include. Native dependencies such as
`zstd-sys` also require a working C compiler; Rust's bundled GCC is only a
linker. Install a compatible toolchain from [MSYS2](https://www.msys2.org/):

1. Install MSYS2 and follow its [update
   instructions](https://www.msys2.org/docs/updating/), including restarting
   its terminal if prompted.
2. In an **MSYS2** terminal, install the MINGW64 GCC package and its
   dependencies, including binutils:

   ```sh
   pacman -S mingw-w64-x86_64-gcc
   ```

   MINGW64 uses MSVCRT, matching the Rust GNU target's default C runtime.
   MSYS2 has deprecated this environment, but its UCRT64 compiler uses a
   different C runtime; avoid mixing objects and static libraries built
   against the two runtimes.
3. Add `C:\msys64\mingw64\bin` to your user PATH in Windows environment
   settings, adjusting the path if you installed MSYS2 elsewhere. Put it
   before any conflicting GNU tools. Restart VS Code, its terminals and MCP
   servers so they inherit the updated PATH. GCC's compiler subprocess also
   needs this directory on PATH to find its DLLs; setting only an absolute
   compiler path in Cargo is not enough.
4. In a new PowerShell terminal, verify the tools and try a build:

   ```powershell
   Get-Command gcc.exe, g++.exe, ar.exe, dlltool.exe, as.exe -CommandType Application
   cargo build
   ```

All five commands should resolve to the MINGW64 directory. For a single
PowerShell session, instead of changing the user PATH, run
`$env:PATH = "C:\msys64\mingw64\bin;$env:PATH"` before building.

**Future migration:** [rust-lang/rust#157712](https://github.com/rust-lang/rust/pull/157712)
proposes removing the external `dlltool` requirement and `-C dlltool`; it is
still open as of December 20, 2026, with no release version established. Once
a Rust release containing that change is available, check its release notes
before updating. Native dependencies such as `zstd-sys` will still need a C
toolchain and its DLLs available.

### Other potential target architectures

**NOTE:** DFCompanion has been tested with x64 builds *only*.

`build.rs` is written to accommodate x86 and arm64 targets, but this is
untested. You need additional toolchains for these other targets.

#### x86

```ps
rustup target add i686-pc-windows-gnu
```

Potential complication: The build may need an appropriate 32-bit MinGW linker
and libraries. Installing the Rust target alone doesn't guarantee that all
native dependencies can be linked.

If it fails, the linker error should tell you what needs configuring.

#### amd64

```ps
rustup target add aarch64-pc-windows-gnullvm
```

The gnullvm target uses LLVM-based tools rather than GCC/Binutils.

Rust officially documents support for this target, including cross-compilation
from another architecture.

However, it requires an appropriate LLVM-based C toolchain for projects with
native dependencies.

The recommended choices include:

- llvm-mingw
- MSYS2's LLVM/Clang environment

Check that native dependencies of dfcompanion like Wry and the WebView2 bindings
support the ARM64 target.

### Agent sandbox configuration

For sandboxed GNU builds, the agent needs read and execute access to the
MSYS2 installation (for example, `C:\msys64` in the sandbox's read-only
paths) and write access to the workspace build directory. The agent's
environment must also contain `C:\msys64\mingw64\bin` on PATH; sandbox path
permissions do not modify PATH. Restart the agent or MCP server if necessary
to pick up environment or policy changes. Other toolchain and Cargo cache
paths must also be accessible under the sandbox's normal Rust configuration.

## Configure and build

Store the Dwarf Fortress installation root — the directory containing
`dfhack-config` — and the DFHack installation root — the directory containing
`hack\scripts` once per user:

```powershell
.\tools\Set-DFInstallPaths.ps1 -DfInstallDir 'E:\SteamLibrary\steamapps\common\Dwarf Fortress' -DfhackInstallDir 'E:\SteamLibrary\steamapps\common\DFHack'
```

This sets the user environment variables `DF_INSTALL_DIR` and
`DFHACK_INSTALL_DIR`, which the development tools and the committed
`.luarc.json` read from every worktree. To change installations, rerun the
script. Restart VS Code, terminals and MCP servers after changing user
variables. Pass `-Scope Process` to set them only for the current PowerShell
session. These variables hold development paths, not credentials.

Optionally, you can then register the project's `lua\scripts_modinstalled`
directory in `dfhack-config\script-paths.txt` under the DF installation by
running `.\tools\Update-DFHackScriptPaths.ps1`. DFHack reads `script-paths.txt`
only at startup, so restart it to apply changes. This allows DFHack to use the
copies of Lua scripts that are in your project worktree, without copying them to
the Dwarf Fortress installation.

- Without options, reports the DFCompanion project script path currently
  registered in `script-paths.txt`, or that there is none.
- `-Add` adds or replaces the single managed entry.
- `-Remove` removes the entry, for example to test with an installed copy of
  the mod instead of the project scripts.

DFHack can therefore get the Lua scripts from either of two places:

| | Installed in `mods\dfcompanion` | Project tree on the script path |
| --- | --- | --- |
| Set up by | DFCompanion's installer | `Update-DFHackScriptPaths.ps1 -Add` |
| DFHack loads | The bytes DFCompanion last wrote | `lua\scripts_modinstalled` directly |
| Changing Lua requires | `cargo build`, install, restart DF | Restart or reload only |

Scripts are embedded at build time, so editing a Lua file without rebuilding
leaves the installer at the previously built revision. The project tree takes
precedence over an installed copy; if the two differ, DFCompanion reports the
running bridge as incompatible. Prefer one mode at a time.

To save typing `dfhack-run.exe`, `.\tools\Set-DFHackAlias.ps1` defines a global
`dfh` alias for it in the current PowerShell session. It uses the configured
DFHack installation, or `PATH` when none is configured.

### Lua language server configuration

The Lua scripts run inside DFHack and use its globals (`dfhack`, `df`,
`mkmodule`, and so on) and its Lua libraries. The committed `.luarc.json`
configures [Lua Language Server](https://luals.github.io/) (for example the VS
Code Lua extension) to use Lua 5.3, declare the DFHack globals, and resolve
`require()` calls against `hack\lua` and `hack\scripts` under
`${env:DFHACK_INSTALL_DIR}` in the installation.

Edit `.luarc.json` to change the shared settings.

The language server has no type information for `dfhack.*` or `df.*`, so it does not check those fields.

Build the service:

```powershell
cargo build
```

To run a second instance without interfering with the writable one, use a
different port and read-only mode, for example
`target\debug\dfcompanion.exe --read-only --port 3001`. Restart any older
writable instance first so it participates in the writer lock. Read-only game
access requires the Lua bridge to be installed as below. Pass
`-CompanionPort 3001` to `tools\dfcompanion-mcp.ps1` when connecting the
developer MCP server to that instance. See `dfcompanion --help` for all options.

DFCompanion installs and updates its embedded Lua scripts in the connected
Dwarf Fortress installation itself. When DFHack is reachable, its install dialog
offers **Install**, **Update** or **Repair** as needed; **Settings → Check mod
health…** checks again at any time. The scripts are written under
`<df-root>\mods\dfcompanion`, and DFHack loads mods at startup, so restart
Dwarf Fortress afterwards. To test an installed copy instead of the project
scripts, remove the `script-paths.txt` entry first with
`.\tools\Update-DFHackScriptPaths.ps1 -Remove`.

### Game-state reporting

The service polls DFHack every two seconds for loading state. Once the fortress
is ready and its chat state is restored, session-guarded polls retrieve bounded
urgent-announcement IDs, game time, and pause state. The saved processed
announcement ID starts catch-up; later polls use the last read ID. If old
reports may have expired, the service warns the player. A full event queue
leaves the cursor unchanged for retry.

Periodic check-ins use game-time deadlines stored with fortress settings. The
Companion compares each observed time with the saved deadline, coalesces missed
intervals, and advances the deadline after admitting the check-in. The setting
is off by default; the browser toggle enables a 1,200-tick interval. Site
settings and deadlines become durable when the game is saved.

The bridge is loaded by the lifecycle poll; it does not push events or require
enabling. Its map callbacks invalidate fortress session IDs on unload.

For a release build:

```powershell
cargo build --release
```

The first Cargo build downloads dependencies, so network access is required.
Cargo places outputs under `target`. `Cargo.lock` is committed for reproducible
application dependency resolution.

## Native window

DFCompanion opens its UI in a native window backed by Microsoft Edge WebView2.
Pass `--no-window` to run headlessly and open the printed URL in a browser
instead (useful for development and testing).

### WebView2 runtime requirement

Install the free
[Microsoft Edge WebView2 Evergreen Runtime](https://developer.microsoft.com/en-us/microsoft-edge/webview2/)
before running DFCompanion. If the runtime is missing or broken, DFCompanion
shows a native error dialog with a link to the download page and exits.

Do **not** confuse an installed Microsoft Edge browser with the WebView2
Runtime; they are separate components.

### Bundled WebView2Loader.dll

The build script copies `WebView2Loader.dll` from `bin/x64/` into the build
output directory alongside `dfcompanion.exe`. This is the loader shim from the
WebView2 SDK — it is not the runtime itself and does not constitute bundling the
runtime. Its presence lets the process start and reach `main()` on both MSVC and
GNU toolchains, so that a missing runtime produces an actionable error dialog
rather than a silent OS-loader failure.

## Tests

Run the Rust tests:

```powershell
cargo test
```

When Cargo is run from the repository root or a subdirectory, its configuration
defaults the Rust test harness to one thread because tracing callsite interest
is process-global. This serializes all tests in each test binary, including
tests that emit tracing without installing a subscriber. An explicitly set
`RUST_TEST_THREADS` or `--test-threads` overrides the default; running test
binaries directly bypasses Cargo's configuration.

Rust unit tests use an isolated in-memory credential vault per configuration
repository; they do not read or write OS credentials. Production builds use the
OS vault, including application code exercised by integration tests.

### Live-game tests

`tests/live_game_tests.rs` talks to a real game through DFHack's remote
interface. These tests are marked `#[ignore]`, so plain `cargo test` skips them.
They are read-only and do not change the game.

Before running them, start Dwarf Fortress with DFHack, load a fortress (a game
with no fort loaded may make some tests fail), and make sure DFHack's remote
server is listening on its default port. Then run them with Cargo from the
repository root:

```powershell
# All live tests
cargo test --test live_game_tests -- --ignored

# One test, with its printed output (e.g. tool results as the AI sees them)
cargo test --test live_game_tests ai_tools_end_to_end -- --ignored --nocapture
```

The Lua sources live under `lua\scripts_modinstalled`, which mirrors the
installed `mods\dfcompanion\scripts_modinstalled` directory. The modules are
DFHack scripts loaded with `reqscript('internal/dfcompanion/<name>')`, not Lua
modules loaded with `require()`. DFHack caches them by path and re-runs a script
when its file changes; modules that cached a dependency's functions need the
dependent module (or the `rpc.dfcompanion` facade) reloaded too. The
`reload_lua_module` helper in the live tests drops the cached query-module
entries while keeping `lifecycle`, then reloads the facade.

For the focused Lua work-order comparison tests, make the Lua tree available
either through `Update-DFHackScriptPaths.ps1 -Add` or an installed copy, then run
`tests/work_order_conditions.lua` with `dofile` using its absolute path. These
tests use synthetic counts and do not change the game. For production
diagnostics, run `tests/production_diagnostics.lua`; it requires a loaded
fortress with a stockpile and does not change the game.

The compact-list fixture uses mocked game objects and loads the project's Lua
modules in isolated environments, without replacing cached live modules. Run it
with DFHack available:

```powershell
cargo test --lib should_reduce_tool_visible_payloads_when_lua_list_details_are_compact -- --ignored --nocapture
```

It checks detail/filter/search/paging behavior and compares complete tool-visible
JSON using the application's token estimator: detail-rich summaries must be at
least 50% smaller and indexes 75% smaller than full pages with the same ten rows.
It also reports the former full/25 default size.

To check whether the game is running first: `Get-Process -Name "Dwarf Fortress"`.

Run the isolated fixtures in `tests\lua\` inside DFHack's Lua environment with
the repository root as their first argument, for example:

```powershell
$dfhack = 'E:\SteamLibrary\steamapps\common\DFHack'
$root = (Get-Location).Path
& "$dfhack\hack\dfhack-run.exe" lua "local f=assert(loadfile([[$root\tests\lua\unit_relations.lua]])); f([[$root]])"
```

The fixtures are `announcement_urgency.lua`, `bridge_info.lua`,
`candidate_coverage.lua`, `clear_chat_data.lua`, `passive_bridge.lua`,
`polling_settings.lua`, and `unit_relations.lua`.
The `bridge_info.lua` fixture loads the real RPC facade with faked game modules
and checks the bridge's lifecycle report against proxy, table and rejecting
registries, so a bridge that is actually loaded is never mistaken for one that
is not.
The `unit_relations.lua` fixture checks complete deity
relationships, filtering, both paging cursors, missing data and the 12 KiB
response budget without changing the game. `candidate_coverage.lua` checks
candidate skill matching and labor-coverage evidence using mock units. These
source fixtures do not require a loaded fortress or an installed copy of the
mod.
The focused live dispatcher check is:

```powershell
cargo test --test live_game_tests should_list_deities_with_worshippers_matching_unit_relations -- --ignored --nocapture
```

## Third-party notices

`NOTICE.md` is generated from `about.hbs` and built into the executable
(**Help → Third-party licenses**). After changing dependencies, regenerate it and
check licenses:

```powershell
cargo install cargo-about --locked --features cli
cargo about generate --fail about.hbs -o NOTICE.md
cargo deny check licenses
```

A new license needs approval before it is added to both `deny.toml` and
`about.toml`. Material that is not a Rust crate is listed by hand in `about.hbs`.

## Releasing

A release is the bare MSVC-built `dfcompanion.exe`. `.cargo/config.toml` links the
C runtime statically, so players do not need the Visual C++ runtime.

You need the MSVC toolchain, Node.js, `cargo-about` and `cargo-deny` (see [Third-party
notices](#third-party-notices)), and the [GitHub CLI](https://cli.github.com/),
signed in.

1. Set the version in `Cargo.toml` and build once to update `Cargo.lock`. If
   anything under `lua/` changed since the last release, also increase
   `NUMERIC_VERSION` and change `DISPLAYED_VERSION` in `lua/info.txt`. The mod's
   version is independent of the executable's.
2. Optionally, check everything from any branch without creating a release:
   `.\tools\New-Release.ps1 -CheckOnly`
3. Commit, merge to `main` and push.
4. Run `.\tools\New-Release.ps1`. It runs the checks and tests, builds the
   executable and uploads it as a draft GitHub release.
5. Download the executable from the draft and try it, preferably on another
   computer. Describe the changes in the draft's notes, then publish it. GitHub
   creates the `vX.Y.Z` tag at that point.

If the script reports a DLL that players might not have, find out which dependency
needs it. Add it to the list in `tools\Release.psm1` only if Windows itself
provides it.

## Web UI libraries

The web UI renders conversation text as Markdown with [marked](https://github.com/markedjs/marked) and sanitizes it with [DOMPurify](https://github.com/cure53/DOMPurify). Their minified builds are committed in `static/vendor/` and compiled into the binary, so building the service does not need Node or pnpm. To change versions, edit `package.json` and run `pnpm install`, then `scripts\update-vendor.ps1`, which installs from the lockfile and copies the builds into `static/vendor/`. Commit the lockfile and the vendored files.

## Run the service manually

After a Debug build:

```powershell
.\target\debug\dfcompanion.exe
```

Without `--port`, the HTTP UI listens on an OS-assigned port on `127.0.0.1` and
prints the URL. Pass `--port 3000` to listen on port 3000.
The conversation window and Markdown copy retain the latest 500 notifications,
including hidden categories. The copy reflects the selected visibility filters
and groups consecutive visible messages of the same kind.
Each chat page uses one persistent event stream for notifications and live
controls, including in background tabs. Reconnection replays missed retained
notifications and refreshes the current control state.

### Multiple instances

Only one writable instance can run at a time. To run a second one alongside it,
start it with `--read-only`. A read-only instance cannot change fortress
settings, configuration, credentials or UI preferences, or pause the game. Its
chat and notebook changes are temporary, and automatic turns and disk telemetry
are disabled. Startup orientation and AI calls you initiate can still use
provider quota. `--capture-ai-failures` and `--trace-to-file` cannot be combined
with `--read-only`, and with `--research` the `articles` directory must already
exist. Configuration is loaded when an instance starts. Read-only game access
requires the matching Lua bridge to be installed and Dwarf Fortress restarted.

Run `dfcompanion --help` for all command-line options.

Console tracing goes to stdout at WARN or ERROR, independently of `RUST_LOG`.
To write tracing output to a file, specify `--trace-to-file <path>`; the file
is created or overwritten at startup. To send tracing events to the conversation,
specify `--trace-to-conversation`. Both optional destinations use `RUST_LOG`
(default `info`), for example:

```powershell
$env:RUST_LOG = "info,dfcompanion::ai=debug"
.\target\debug\dfcompanion.exe --trace-to-file .\dfcompanion-trace.log --trace-to-conversation
```

Matching tracing events appear in the conversation as Tracing messages prefixed
with their log level. The Tracing visibility filter is off by default; enable it
to show these messages in the window and Markdown copy.

To investigate a slow Providers page, opt into its timing events and reproduce
the delay:

```powershell
$env:RUST_LOG = "warn,dfcompanion::provider_timing=debug"
.\target\debug\dfcompanion.exe --trace-to-file .\provider-timing.log
```

The trace records total page and provider-listing times, configuration read-lock
wait, and each sequential credential-vault lookup in milliseconds. Numbered
request and listing spans correlate concurrent events; lookup ordinals identify
their position within a listing, not a provider. Failed operations are marked
without recording error details. These timing events contain no provider names,
IDs, URLs, or keys. Other enabled trace targets may have different privacy
properties; the trace file is overwritten on startup.

Structured prompt estimates and provider-usage records use the default-on,
metadata-only Companion telemetry rather than formatted usage messages, including
for turns or compactions that later fail or are cancelled. Telemetry is independent
of `RUST_LOG` and does not enter these tracing destinations; see
[Telemetry and development limits](./docs/telemetry.md).
The [telemetry analyzer tests](./tools/tests/analyze-telemetry.tests.ps1) and
[MCP subprocess tests](./tools/tests/dfcompanion-mcp.tests.ps1) run locally
without a provider or game:

```powershell
.\tools\tests\analyze-telemetry.tests.ps1
.\tools\tests\dfcompanion-mcp.tests.ps1
```

Chat drafts, immediate preference saving and management-dialog drafts have
browser-script regression tests, requiring Node.js:

```powershell
node --test .\tools\tests\chat-draft.tests.js .\tools\tests\preferences.tests.js .\tools\tests\management.tests.js
```

Trace output may contain sensitive diagnostic information; review it before sharing.

## VS Code

After running setup once, press **F5** with **Debug DFCompanion** selected.
Its pre-launch **Build DFCompanion (Debug)** task builds the service, and the
debugger starts `target\debug\dfcompanion.exe` on port 3000 (the port the
developer MCP server expects), with `--capture-tool-evidence` enabled.

The launch configuration uses the CodeLLDB debugger. Rust Analyzer alone provides language support but does not provide native debugging.

The default launch configuration includes `--capture-tool-evidence`, enabling
bounded, memory-only tool argument/result capture for eavesdrop reviews in both
debug and Run Without Debugging sessions. Standalone launches still require
opting in explicitly.

For the Lua scripts, install a Lua language server extension (such as the Lua
extension by sumneko). It reads `.luarc.json`; see [Lua language
server configuration](#lua-language-server-configuration).

## Project development MCP server

[`.mcp.json`](./.mcp.json) configures the `dfcompanion-dev` stdio server,
implemented by [tools/dfcompanion-mcp.ps1](./tools/dfcompanion-mcp.ps1). It replaces
the old project `dfhack` server; restart/reload the project MCP configuration in
your client after updating. Existing client tool-approval controls still apply.

- `dfhack_run` retains DFHack command execution and separate argument support.
  The executable is resolved from `DFHACK_INSTALL_DIR` or `PATH` on each game call.
- `list_telemetry_logs` returns filenames, byte sizes and UTC modification times,
  newest first, in pages from the application's local-data `telemetry` directory. A missing
  directory is reported explicitly with an empty list.
- `analyze_telemetry_logs` reuses the [local analyzer](./tools/analyze-telemetry.ps1).
  Omit arguments to analyze all retained logs together, or pass `files`, an array
  of filenames returned by the listing tool. It does not accept arbitrary paths.
  Active logs are read without blocking the writer. Incomplete captures remain
  analyzable, with warnings represented in the report. The default `overview`
  section is compact. Select `operations`, `tools`, `requests`, `compactions`
  or `issues` for details. Exact `run_id`, `source`, `outcome`, `suppressed`
  (`"true"`, `"false"` or `"unknown"`) and `min_latency_ms` filters apply before
  aggregation; settings/run/build groups remain separate. `sort_by` ranks
  operations descending by `latency_ms` (default), `requests`, `tools` or
  `operation_id`. Capture gaps/losses cover all selected files even when filters
  match nothing; use `issues` for their paged details. The standalone analyzer
  still defaults to its full report; `-View` selects the same compact sections.

- `get_recent_activity` reads the running Companion's recent conversation,
  warnings/reports, lifecycle, pending work and operation summaries. It defaults
  to the latest 10 **conversation-only** notifications (`user`/`companion`).
  Use `view: "messages"` for all non-tracing kinds, or `kinds` as a comma-separated
  filter. Filtering precedes paging. `view: "operations"` returns compact
  operation summaries, optionally filtered by `source`, instead of messages.
  Message text defaults to 512 Unicode characters (`text_chars`: 1..1024).
  Resume forward with `next_after_id` as `after_id`, `notification_epoch` as
  `epoch` and `instance_id`. Backfill with `next_before_id` as `before_id` and the
  same identity/epoch; do not combine both cursors. Forward cursors never advance
  past eligible messages omitted by the byte/row limit. To read more text, select
  `message_id` with epoch/identity and use `text_offset`/`text_chars`; this reaches
  all text still retained in notification history, not merely an 8 KiB excerpt.
- `inspect_operation` accepts an operation ID and its process identity from
  activity. It returns request/tool metadata, input/output notification
  correlation in a compact `timeline` view, including failed, cancelled
  and suppressed attempts. Evicted operations or stale process identities fail
  explicitly rather than returning an empty success. Filter timeline/events by
  `request`, select `view: "events"` for metadata, or `view: "summary"` for full
  settings and lifecycle disposition. For a captured payload, use `view: "evidence"`,
  its timeline `evidence_event_index`, `part: "arguments"` or `"result"` (default),
  and `text_offset`/`text_chars`. Event indexes distinguish repeated same-name calls.
- `list_companion_tools` returns compact names/descriptions with per-tool
  `query_allowed` flags. Select `name` and `schemas: true` for a full schema in
  the native `schema` field. `query_companion` invokes those tools without a provider call
  or a chat message. Use `tool_help` for full tool semantics, game tools for
  current observations, `search_knowledge`/`read_knowledge` for effective articles
  (including live overrides), and `search_notes`/`read_note` for current notes.
  Notebook edits, unknown tools and game actions are rejected.
  Oversized query results fail explicitly; use `text: true` and
  `text_offset`/`text_chars` to page their JSON text. Each page re-runs the
  read-only query: it is **not** a frozen historical snapshot. Text fragments
  are not complete JSON objects.

Collection pages use `page.next_offset` with `offset` and the same filters/view
(`get_recent_activity` messages instead use their ID cursors). `limit` defaults
to 10, maximum 100; the serialized byte budget may return fewer rows. HTTP
inspection responses and MCP telemetry projections target **5 KiB**, including
metadata; the final serialized MCP response is capped at **12 KiB**, after JSON
string escaping and the protocol envelope. A single oversized row or response
is an explicit error, not silent truncation or an empty success. These deterministic
projections need no AI summarizer, arbitrary file access or terminal post-processing.
Pages are live observations and can change between calls. Keep identities,
observation times, reset reasons, capture gaps and continuation fields together.

For example, start with `{}` activity/telemetry calls, then use
`{"view":"operations","source":"game_report"}` on activity or
`{"section":"operations","source":"game_report","min_latency_ms":30000}` on
telemetry to find slow automatic turns. Inspect a selected operation's timeline,
then request only its suspicious call's evidence text.

Inspection endpoints are under `/api/inspect/` on the existing localhost
listener. Exact Host validation still applies; requests with `Origin` or
`Sec-Fetch-Site` are rejected, responses are `no-store`, and there is no CORS.
These are local development APIs, not a credential-based authorization boundary
against other local processes. The MCP client fixes the destination to
`127.0.0.1:3000`, disables proxies/redirects, and bounds responses to 2 MiB with a
10-second timeout. At most one inspection query runs at once; its HTTP deadline
is 8 seconds, and a timed-out underlying query holds the slot until it finishes.
No query is queued indefinitely.

Recent operation metadata is always retained in bounded process memory, even
with `--no-telemetry`. Tool argument/result capture is **off by default**.
Launch Companion with `--capture-tool-evidence` before the interactions to review
to enable it. The ring holds 32 operations with a 128 KiB event-data budget each;
tool argument and returned-result excerpts each have an 8 KiB byte limit.
Truncation, dropped events and evictions are reported; terminal metadata remains
available when the event budget fills. Evidence disappears on restart and never
enters telemetry or saved games. It is not a full transcript/prompt recorder.

Say "eavesdrop" to request the repository's on-demand review workflow: inspect
recent interactions and telemetry, investigate tool/knowledge gaps as needed,
then report actionable evidence and recommendations. It does not start
unattended monitoring, change configuration, or trigger AI calls.

Telemetry tools are read-only and do not require DFHack or a running Companion.
To review a different capture directory, add `-TelemetryDirectory` and its path
to the server's launch arguments. This is launch configuration, not a tool input.
For an alternate/test Companion listener, set `-CompanionPort` at MCP server
launch; tool calls cannot select another host, URL or port. Runtime inspection
requires the new Companion build and a reloaded MCP client; it cannot recover
evidence from earlier processes.
The [MCP subprocess tests](./tools/tests/dfcompanion-mcp.tests.ps1) exercise the
stdio protocol, a loopback HTTP fixture and a fake DFHack executable without
contacting a live game.

## Architecture note

The `dfhack-remote` crate queries DFHack's remote API, including the passive Lua bridge. Player input and polled game signals use separate bounded queues of 50 items each. Automatic announcement responses and periodic check-ins are independently configurable. Provider adapters use HTTPS directly, while provider/model settings are stored in per-user local application data and API keys use the operating system credential vault.
