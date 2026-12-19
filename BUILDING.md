# Building DFCompanion

This guide covers developer setup and local builds. User-oriented setup, Lua
usage, AI-provider plans, and model suggestions are in [README.md](./README.md).

## Windows prerequisites

The companion service is written in Rust, with CMake as the build entry point and Cargo managing Rust dependencies.

Install:

- Git
- CMake 3.24 or later
- Rust stable through [rustup](https://rustup.rs/), with either the MSVC or GNU
  Windows toolchain described below
- Dwarf Fortress and DFHack (tested with Dwarf Fortress 53.16 and DFHack 53.16-r2)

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
`rust-toolchain.toml` can select a different toolchain. Existing CMake build
directories may still reference an old generator or compiler setup; configure
a separate build directory if needed. VS Code, MCP servers, and terminals
inherit their own environments, so restart them after changing PATH. If the
GNU linker reports missing startup objects or libraries, check for an incomplete
or conflicting GCC earlier on PATH before installing or selecting MinGW-w64.

## Configure and build

Configure CMake with the path to the DFHack installation root—the directory containing `hack\scripts`:

```powershell
cmake -S . -B build -DDFHACK_INSTALL_DIR="E:/SteamLibrary/steamapps/common/DFHack"
```

CMake stores the directory in the local `build` cache, so it need not be repeated. To change installations, rerun configuration with a new path.

### Lua language server configuration

The Lua scripts run inside DFHack and use its globals (`dfhack`, `df`, `mkmodule`, and so on) and its Lua libraries. Configuring CMake with `DFHACK_INSTALL_DIR` also generates `.luarc.json` in the repository root from the template `.luarc.json.in`. This configures [Lua Language Server](https://luals.github.io/) (for example the VS Code Lua extension) to use Lua 5.3, declare the DFHack globals, and resolve `require()` calls against `${DFHACK_INSTALL_DIR}/hack/lua` and `${DFHACK_INSTALL_DIR}/hack/scripts`.

`.luarc.json` contains a machine-specific path and is ignored by git. Edit `.luarc.json.in` to change the shared settings, then rerun the CMake configure step to regenerate the file. If `DFHACK_INSTALL_DIR` is empty, configuration prints a warning and skips generating the file, and the language server will report DFHack globals and modules as undefined.

The language server has no type information for `dfhack.*` or `df.*`, so it does not check those fields.

Build the service:

```powershell
cmake --build build --config Debug
```

Build the service and install/update the Lua script in DFHack:

```powershell
cmake --build build --config Debug --target install-dfhack-script
```

The install target builds DFCompanion and copies `lua/plugin/*.lua` to `${DFHACK_INSTALL_DIR}/hack/scripts` and the remaining `lua/**/*.lua` files to `${DFHACK_INSTALL_DIR}/hack/lua`, only when the contents differ. The latter holds `rpc.dfcompanion`, the module the service calls through DFHack's `RunLua` RPC (DFHack only permits modules named `rpc.*`), plus private `dfcompanion.internal.*` domain modules. The target fails with a configuration hint if the setting is empty or the expected scripts directory does not exist. A running game caches modules it has already loaded, so after changing a `lua/` file, restart the game or clear the facade and all its internal modules in the DFHack console:

```lua
for name in pairs(package.loaded) do
    if name == 'rpc.dfcompanion' or name:match('^dfcompanion%.internal%.') then
        package.loaded[name] = nil
    end
end
```

### Game-state reporting

The service tracks how far the game has loaded—DFHack reachable, world loaded, fortress loaded, and the fortress name—so its AI game tools stay inert until a fortress is ready; this avoids querying fort data while a fortress is loading, which can crash the game. The state is kept current two ways. `lua/plugin/dfcompanion.lua` pushes it to the service on DFHack's world/map load and unload events, and the service also polls DFHack for it (about every 20 seconds), so the state converges even if no push arrives, such as when the service starts while a fortress is already loaded.

Plugin HTTP requests and responses carry an ephemeral fortress session ID. On a
mismatch, the request is rejected, the service queries DFHack to resynchronize,
and the plugin retries on a later frame. A failed urgent announcement ID is retained and
the game is paused; the player can unpause after delivery. Game RPCs are
session-guarded.

Periodic check-ins use the plugin's game-tick scheduler, independently of
announcement forwarding. The fortress-specific setting is off by default; the
browser toggle enables a 1,200-tick interval. A missed check-in is retained and
retried without pausing the game. Site settings and deadlines become durable
when the game is saved, while the service acknowledges delivery in memory.

The push is registered when the script runs, independently of the `enable dfcompanion` event-forwarding toggle. Once loaded, the script restores the forwarding setting from fortress site data on map load. A fortress with no companion site data remains unconfigured until it contacts the service, then enables forwarding and saves the setting; older site data without an enabled field defaults to enabled. Failed announcements while unconfigured are logged and skipped without pausing. `enable dfcompanion` and `disable dfcompanion` save the setting for the current fortress. The service's lifecycle poll loads the script; to load it at DFHack startup, add `dfcompanion status` to a `dfhack-config/init/dfhack*.init` file (it works with no fortress loaded). When forwarding is enabled, only urgent announcement IDs are pushed. A delivery failure retains the highest undelivered ID and pauses the game; restarting the service and unpausing retries it. Pending IDs are discarded with a warning on fortress unload rather than sent to a different fortress. On restoration or re-enabling, the latest retained urgent announcement is checked for missed work.

For a release build:

```powershell
cmake --build build --config Release
```

The first Cargo build downloads dependencies, so network access is required. CMake places Cargo outputs under `build/cargo`. `Cargo.lock` is committed for reproducible application dependency resolution.

## Tests

Run the Rust tests through CTest:

```powershell
ctest --test-dir build -C Debug --output-on-failure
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

`tests/live_game_tests.rs` talks to a real game through DFHack's remote interface. These tests are marked `#[ignore]`, so CTest and plain `cargo test` skip them. They are read-only and do not change the game.

Before running them, start Dwarf Fortress with DFHack, load a fortress (a game with no fort loaded may make some tests fail), and make sure DFHack's remote server is listening on its default port. Then run them with Cargo from the repository root:

```powershell
# All live tests
cargo test --test live_game_tests -- --ignored

# One test, with its printed output (e.g. tool results as the AI sees them)
cargo test --test live_game_tests ai_tools_end_to_end -- --ignored --nocapture
```

For the focused Lua work-order comparison tests, install the Lua modules,
reload `dfcompanion.internal.items`, `dfcompanion.internal.work`, and
`rpc.dfcompanion` in DFHack, then run `tests/work_order_conditions.lua` with
`dofile` using its absolute path. These tests use synthetic counts and do not
change the game. For production diagnostics, also reload
`dfcompanion.internal.places` and run `tests/production_diagnostics.lua`; it
requires a loaded fortress with a stockpile and does not change the game.

The compact-list fixture uses mocked game objects and loads source and installed
Lua modules in isolated environments, without replacing cached live modules.
After installing, run it with DFHack available:

```powershell
cargo test --lib should_reduce_tool_visible_payloads_when_lua_list_details_are_compact -- --ignored --nocapture
```

It checks detail/filter/search/paging behavior and compares complete tool-visible
JSON using the application's token estimator: detail-rich summaries must be at
least 50% smaller and indexes 75% smaller than full pages with the same ten rows.
It also reports the former full/25 default size. For normal live queries after
these modules change, reload `dfcompanion.internal.common`,
`dfcompanion.internal.work`, `dfcompanion.internal.places`, and the dependent
`rpc.dfcompanion` facade with Companion paused or stopped.

To check whether the game is running first: `Get-Process -Name "Dwarf Fortress"`.

## Web UI libraries

The web UI renders conversation text as Markdown with [marked](https://github.com/markedjs/marked) and sanitizes it with [DOMPurify](https://github.com/cure53/DOMPurify). Their minified builds are committed in `static/vendor/` and compiled into the binary, so building the service does not need Node or pnpm. To change versions, edit `package.json` and run `pnpm install`, then `scripts\update-vendor.ps1`, which installs from the lockfile and copies the builds into `static/vendor/`. Commit the lockfile and the vendored files.

## Run the service manually

After a Debug build:

```powershell
.\build\cargo\debug\dfcompanion.exe
```

The HTTP UI and Lua event endpoint listen on `127.0.0.1:3000`.
The conversation window and Markdown copy retain the latest 500 notifications,
including hidden categories. The copy reflects the selected visibility filters
and groups consecutive visible messages of the same kind.
Each chat page uses one persistent event stream for notifications and live
controls, including in background tabs. Reconnection replays missed retained
notifications and refreshes the current control state.

Console tracing goes to stdout at WARN or ERROR, independently of `RUST_LOG`.
To write tracing output to a file, specify `--trace-to-file <path>`; the file
is created or overwritten at startup. To send tracing events to the conversation,
specify `--trace-to-conversation`. Both optional destinations use `RUST_LOG`
(default `info`), for example:

```powershell
$env:RUST_LOG = "info,dfcompanion::ai=debug"
.\build\cargo\debug\dfcompanion.exe --trace-to-file .\dfcompanion-trace.log --trace-to-conversation
```

Matching tracing events appear in the conversation as Tracing messages prefixed
with their log level. The Tracing visibility filter is off by default; enable it
to show these messages in the window and Markdown copy.

To investigate a slow AI accounts page, opt into its timing events and reproduce
the delay:

```powershell
$env:RUST_LOG = "warn,dfcompanion::account_timing=debug"
.\build\cargo\debug\dfcompanion.exe --trace-to-file .\account-timing.log
```

The trace records total page and account-listing times, configuration read-lock
wait, and each sequential credential-vault lookup in milliseconds. Numbered
request and listing spans correlate concurrent events; lookup ordinals identify
their position within a listing, not an account. Failed operations are marked
without recording error details. These timing events contain no account names,
IDs, URLs, or keys. Other enabled trace targets may have different privacy
properties; the trace file is overwritten on startup.

Structured prompt estimates and provider-usage records use the default-on,
metadata-only Companion telemetry rather than formatted usage messages, including
for turns or compactions that later fail or are cancelled. Telemetry is independent
of `RUST_LOG` and does not enter these tracing destinations; see
[Companion telemetry and development limits](./README.md#companion-telemetry-and-development-limits).
The [telemetry analyzer tests](./tools/tests/analyze-telemetry.tests.ps1) and
[MCP subprocess tests](./tools/tests/dfcompanion-mcp.tests.ps1) run locally
without a provider or game:

```powershell
.\tools\tests\analyze-telemetry.tests.ps1
.\tools\tests\dfcompanion-mcp.tests.ps1
```

The chat draft behavior also has a browser-script regression test, requiring
Node.js:

```powershell
node --test .\tools\tests\chat-draft.tests.js
```

Trace output may contain sensitive diagnostic information; review it before sharing.

## VS Code

The workspace includes a **Build and Install DFCompanion (Debug)** task. After configuring CMake with `DFHACK_INSTALL_DIR`, press **F5** with **Debug DFCompanion** selected. The pre-launch task builds the service and installs the Lua script; the debugger then starts the service and VS Code opens the web UI in the default browser when it detects the ready message.

The launch configuration uses the CodeLLDB debugger. Rust Analyzer alone provides language support but does not provide native debugging.

The default launch configuration includes `--capture-tool-evidence`, enabling
bounded, memory-only tool argument/result capture for eavesdrop reviews in both
debug and Run Without Debugging sessions. Standalone launches still require
opting in explicitly.

For the Lua scripts, install a Lua language server extension (such as the Lua extension by sumneko). It reads the `.luarc.json` generated by CMake; see [Lua language server configuration](#lua-language-server-configuration).

## Project development MCP server

[`.mcp.json`](./.mcp.json) configures the `dfcompanion-dev` stdio server,
implemented by [tools/dfcompanion-mcp.ps1](./tools/dfcompanion-mcp.ps1). It replaces
the old project `dfhack` server; restart/reload the project MCP configuration in
your client after updating. Existing client tool-approval controls still apply.

- `dfhack_run` retains DFHack command execution and separate argument support.
  The executable is resolved from the CMake cache or `PATH` on each game call.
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

The `dfhack-remote` crate is used separately for queries to DFHack's remote API; it is not the Lua-to-Companion event transport. Plugin/Lua events and web chat share a bounded queue of 50 items. Reports are buffered for the next player-triggered AI turn; they do not trigger API calls on their own. Provider adapters use HTTPS directly, while provider/model settings are stored in per-user local application data and API keys use the operating system credential vault.
