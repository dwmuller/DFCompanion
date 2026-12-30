# Embedded Lua Distribution and Self-Managed Installation

Design record for the work that makes DFCompanion (DFC) a standalone Windows
executable which installs and updates its own DFHack Lua scripts into the
connected Dwarf Fortress installation.

This document replaces the `WORKORDER-WRY.md` work order that specified it.

## Goal

1. Download and extract DFCompanion.
2. Start DFCompanion and Dwarf Fortress, in either order.
3. DFC connects to DFHack through its existing RPC interface.
4. DFC determines whether its Lua scripts are installed and compatible.
5. If installation or updating is necessary, DFC offers to perform it.
6. Anything other than a fully current installation is reported with detail,
   and AI processing is paused.
7. After writing scripts, DFC asks for a Dwarf Fortress restart. Once the
   restarted game loads the installed scripts, the next check finds everything
   current and resumes AI processing if the check itself paused it.
8. Normal operation proceeds once the Lua bridge is active and compatible.

The executable must not depend on its installation location.

## Established decisions

- DFC is an independent application. DFHack does not launch, stop, or restart
  it.
- DFC and Dwarf Fortress can start in either order; DFC keeps running when DF
  exits or crashes.
- DFHack's core RPC interface, including `RunLua` and `RunCommand`, is
  available independently of DFC's scripts.
- Lua scripts are embedded in the DFC executable at build time.
- Installation and updates require user approval; DFC never installs silently.
- DFC does not hot-reload scripts in a running game. Dwarf Fortress loads the
  mod's `scripts_modinstalled/dfcompanion.lua` itself at startup and on world
  load, so a restart is the reliable way to pick up changed scripts.
- The distribution binaries (`dfcompanion.exe`, `WebView2Loader.dll`) are
  separate artifacts and are **not** installed into the mods directory. Only
  the Lua distribution is managed by the installer.
- `mods/dfcompanion/` is the install destination, relative to the DF
  installation folder reported by DFHack.
- PowerShell installation and development scripts remain developer tools.
- The `dfcompanion` DFHack console command is neither redesigned nor removed.
- Support remains Windows x64; no cross-compilation infrastructure.
- No process management in the Lua plugin.

## Verified environment facts

These were established by inspecting the DFHack source, the `dfhack-remote`
crate, and by read-only probing of a running DFHack instance.

| Fact | Evidence |
| --- | --- |
| The DF installation directory is reachable from core RPC with no world loaded | `dfhack.getDFPath()` returns the DF root |
| `RunLua` cannot execute ad-hoc code | `Lua::PushModule` (`library/LuaTools.cpp`) consults `package.loaded[module]` and otherwise calls the standard `require`, whose `package.path` only covers `hack/lua/?.lua`. The module must already be in `package.loaded`. |
| Console text is capturable from `RunCommand` | `dfhack-remote`'s `channel.rs::request_raw` accumulates `Reply::Text` fragments into `Reply.fragments` |
| The DFC bridge has no bootstrap | Every call site uses `run_lua(module = "rpc.dfcompanion", ..)`. `package.loaded['rpc.dfcompanion']` is only set by `dfcompanion.lua`, which DFHack runs as a module script from the mod's script path. |
| A mod's `scripts_modinstalled/dfhack.init` is inert | No DFHack source supports per-mod `dfhack.init`; `Core::handleLoadAndUnloadScripts` only reads `dfhack-config/init`, the DF root, and `save/<world>/init`. |
| Mid-session mod installs are not auto-discovered | `Core::loadModScriptPaths` runs only on `SC_CORE_INITIALIZED`, `SC_WORLD_LOADED`, and `SC_WORLD_UNLOADED`. |
| There are two independent script caches | `dfhack.internal.scripts` is path-keyed and mtime-invalidated; `package.loaded` is module-keyed. DFC no longer reloads either at runtime. |
| Loaded modules survive deleting the mod folder, but `reqscript` does not | Once loaded, functions in `package.loaded['rpc.dfcompanion']` keep running after `mods/dfcompanion` is removed. `reqscript('dfcompanion')`, however, checks the file and fails when it is gone. The facade therefore loads `dfcompanion.lua` only through DFHack's startup/world-load script manager, never from a lifecycle query. |
| Lifecycle query failure is not proof DFHack is gone | `query_lifecycle` runs through the DFCompanion scripts; the poller asks DFHack core (`get_version_info`) before declaring DFHack unreachable or clearing the known fortress session. |
| `dfhack.onStateChange` is not a table | Live DFHack exposes it as a proxy object: `type()` returns `userdata`, its metatable carries no `__index`/`__pairs`, and yet `pairs` yields callbacks and `dfhack.onStateChange.dfcompanion_lifecycle` reads back as a function. Registration is therefore tested by reading the proxy directly inside a `pcall`, because the proxy can raise on an unexpected key. |
| DFHack is often installed separately from DF | Here DF is at `E:\SteamLibrary\steamapps\common\Dwarf Fortress` and DFHack at `...\common\DFHack`; the DF directory contains no `hack\`. `dfhack-run.exe` lives at `<DFHack>\hack\dfhack-run.exe`, while the mod directory still resolves under the DF root. |

## Design

### 1. Embedded script management

New module `src/lua_dist.rs` owns the embedded distribution. Files are embedded
with explicit `include_str!` entries in a single table:

```rust
pub(crate) struct EmbeddedFile {
    relative_path: &'static str,  // relative to the mod root, e.g. "scripts_modinstalled/dfcompanion.lua"
    contents: &'static str,
}
```

The table is explicit (per maintainer preference), so a guard test walks
`lua/` at test time and fails when a source file is neither embedded nor on the
documented exclusion list. This keeps the "new scripts need no manual list"
property without a build-time file walker.

The only exclusion is staged executables: `lua/bin/**` and
`lua/scripts_modinstalled/internal/bin/**`. DFHack never loads those as Lua, and
a developer build may still place one there to run from a mod folder, so the
guard test must not demand that they be embedded. Bytes are preserved because
`include_str!` embeds the file verbatim. A previously present
`lua/scripts_modinstalled/dfhack.init` has been deleted; see the fact table
above for why it never had an effect.

Each file exposes its relative path and SHA-256. A `bundled_set_hash` (SHA-256
over `path\0hash\n` in sorted order) identifies the embedded set as a whole.
Mod identity (`[ID:...]`, `[NUMERIC_VERSION:...]`, `[DISPLAYED_VERSION:...]`) is
parsed at runtime from the embedded `info.txt`, so there is one source of truth.

### 2. Installation directory discovery

Discovery uses core RPC only:

```rust
client.core().run_command(CoreRunCommandRequest {
    command: "lua".to_owned(),
    arguments: vec![snippet.to_owned()],
})
```

The Lua snippet `pcall`s each query and prints one sentinel-delimited JSON
object between `DFC_DISCOVERY_BEGIN` and `DFC_DISCOVERY_END`. Rust concatenates
`reply.fragments` and parses strictly between the markers, tolerating console
noise and absent markers. Queried values: `dfhack.getDFPath()`,
`dfhack.getHackPath()`, `dfhack.getConfigPath()`, `dfhack.getSavePath()`,
`dfhack.VERSION`, `dfhack.DF_VERSION`, `dfhack.internal.getScriptPaths()`,
`dfhack.world.isFortressMode()`, `dfhack.isSiteLoaded()`.

Validation before any write: absolute, exists, is a directory, contains `data/`
and either `Dwarf Fortress.exe` or `save/`. Filesystem scanning, Steam library
guessing, and executable-relative resolution are all explicitly rejected; the
development executable lives inside the Lua tree today, so executable-relative
resolution would be actively wrong.

### 3. Installation status representation

Three SHA-256 values per file: **bundled** (embedded), **installed** (on disk),
**recorded** (from metadata written by the last successful install).

| bundled | installed | recorded | classification |
| --- | --- | --- | --- |
| = | = | = | Current |
| any | absent | any | Missing |
| ≠ | = | present | OutdatedAndUnmodified |
| ≠ | ≠ | present | Modified |
| any | present | absent | UnknownProvenance |

An installed file matching the bundled content is current even without metadata.

Metadata lives at `<mod>/data/dfcompanion-install.yaml` (YAML via the existing
`serde_yaml_ng` dependency) and records the metadata format version, the DFC
version responsible for the last successful installation, the bundled set hash,
the install timestamp, and the relative path plus SHA-256 of every managed file.
No historical database is kept. Obsolete files (recorded but no longer bundled)
are reported and never deleted automatically.

Install states used by the UI:

1. `Unavailable` — DFHack is not reachable; no discovery is possible.
2. `Unknown` — connected, discovery has not run yet.
3. `NotInstalled` — no managed files at the target.
4. `Current` — every bundled file is present and unmodified, and the running
   bridge is compatible (or could not be checked).
5. `UpdateAvailable` — differences are only missing or outdated-unmodified files.
6. `RepairNeeded` — managed files are missing from an otherwise current install.
7. `Modified` — one or more target files differ from their recorded hash and
   require explicit confirmation before overwriting.
8. `Installing` — an operation is in progress.
9. `Failed` — the last examination or installation failed and can be retried.
10. `RestartRequired` — files are installed and current on disk, but the running
    bridge is missing or incompatible, or DFC just wrote files and Dwarf
    Fortress must be restarted to load them.

Bridge compatibility is a separate orthogonal axis (compatible, incompatible,
missing, unknown) surfaced as detail on these states rather than as another
state.

`InstallState::is_actionable()` is the single predicate for "this installation
needs the user's attention": it is true for every state except `Unavailable`,
`Unknown`, `Installing`, and `Current`. It drives dialog prompting, the
`mod-unavailable` display override, and whether a check pauses AI processing.
`RestartRequired` is actionable even though it has no install button to offer.

The `mod-unavailable` lifecycle display is a **view-layer override, not a
`LifecycleState` variant**. With the mod files absent, `query_lifecycle` fails,
so the lifecycle state is stuck at `Unreachable` even though DFHack is
reachable. `src/web/templates.rs` computes the override from
`InstallStatus::reachable && InstallStatus::visible && state.is_actionable()`.

### 4. Detection, reporting and AI pause

Detection is unconditional and does not depend on the game reaching a
particular lifecycle stage. The lifecycle poller runs every two seconds:

- When `query_lifecycle` succeeds, DFHack is reachable.
- When it fails, the poller asks DFHack core (`get_version_info`) whether DFHack
  is reachable at all. That call uses no DFCompanion script and prints nothing
  to the DFHack console.

The resulting boolean is sent to the installation coordinator. A transition to
reachable starts **one** examination of the connected game; staying reachable
does nothing, so a broken or missing installation is not re-probed on every
poll. Losing reachability returns to `Unavailable`, and the next connection is
examined afresh. A user-requested check ("Check mod health…") also runs an
examination at any time.

When an examination finishes:

- `Current` means the scripts match this build and the running bridge is
  compatible or could not be checked. Normal operation continues. If the
  coordinator itself had paused AI processing and the user had not resumed it,
  it resumes AI processing and records a status notice saying so. Resuming
  loads the spending file first, as the manual Resume button does, so the
  spending safeguard judges the resume with real data instead of reporting
  missing storage; if the safeguard still keeps AI paused, the notice says the
  scripts are up to date but processing remains paused by the safeguard.
- Any other actionable state is shown in the dialog and in the notice history,
  and AI processing is paused. Subsequent automatic check-ins and AI turns do not
  run. The user can install, update or repair; close the dialog and resume
  manually to continue anyway; or re-request a check from Settings. A pause the
  user set is never taken over, and a manual resume is not overridden by a later
  check.

Writes happen only after an explicit Install/Update/Repair/Retry button and, for
modified or unknown-provenance files, a second confirmation checkbox. After any
file is written the state becomes `RestartRequired`; DFC does not claim the
running game is already using the new scripts. When Dwarf Fortress restarts, the
connection is lost and found again, a new examination runs, and a compatible,
current installation resumes AI processing if the coordinator had paused it.

Notifications are sent through the existing notice history; checks and installs
run one at a time on blocking tasks so they never overlap or block the
conversation loop.

### 5. UI integration

The UI reuses the existing budget-dialog mechanism: a broadcast sender on
`CompanionApp`, an SSE stream named `install-dialog` alongside `budget-dialog`,
a `<dialog>` element in `index.html`, and handler code in
`src/web/static/app.js`.

There is **no install chip**. The header shows the ordinary lifecycle pill, plus
one extra display state, `mod-unavailable` ("DFCompanion mod needs
update/install"), which reuses the pill's markup. Settings has a stable "Check
mod health…" menu item (`POST /install/check`).

The dialog body carries `data-install-open` from `InstallStatus::prompt`, and
`app.js` opens the modal only when it reads `"true"`. The `install-dialog`
stream emits the current status on subscribe, because detection can finish
during startup before the browser has opened its event stream. Closing the
dialog, by its button or Esc, posts `POST /install/dismiss`; the state remains
visible in the header pill and notices, and is not brought forward again during
the same connection. A new detection or "Check mod health…" brings it back.

Actions are Install, Update, Repair or Retry where appropriate. The prompt
addresses the installation as a whole and adds a generated count summary; it
never lists files. When an overwrite could lose local edits, it says that *some*
files were changed locally and requires the confirmation checkbox. File paths,
the target directory, the embedded script version and the bridge line live in
an "Installation details" overlay opened by a `Details…` button. That overlay is
a nested modal `<dialog>`, so it contains focus while it covers the prompt's
buttons; its Esc handler only closes the overlay.

### 6. Bridge compatibility

The Lua facade exposes `bridge_info()`, returning the bridge protocol version,
mod version, module path, whether `dfhack.onStateChange.dfcompanion_lifecycle`
is a function, and `loaded_set_hash`: the `bundled_set_hash` from
`data/dfcompanion-install.yaml` read when the facade module was loaded. Rust
compares the protocol version against a compiled-in expectation, requires the
lifecycle callback, treats a `loaded_set_hash` that differs from the embedded
set's hash as evidence that the running game still holds an earlier script set,
and checks the facade file found through the reported script search order
against the embedded copy. A bridge that answers but fails these checks is
`Incompatible`; a missing module is `Missing`; an inconclusive probe is
`Unknown` and does not by itself turn a current installation into a failure.
The coordinator also keeps an in-memory `restart_pending` flag after writing
files, so checks on the same connection keep reporting `RestartRequired` until
Dwarf Fortress reconnects. After any write it re-inspects the installation and
probes the running bridge: a replacement matching what the game already loaded
becomes `Current` (dialog closes, AI resumes), while a mismatch asks for a
restart with updated details and the header pill reads "Restart Dwarf
Fortress". Replacing a locally modified or unknown-provenance file always asks
for a restart, because the running game may have loaded that edited code and
its recorded set hash cannot reveal the edit. Successful writes always record a Status notice; only failed writes
record a Warning.

There is no live-reload path and no module-load counter. DFHack loads the
mod's `dfcompanion.lua` as a module script when the game starts (and on world
load); the bridge is expected to be loaded by the time a restarted game
answers.

## Distribution and user-facing behaviour

**Distribution.** DFCompanion ships as a standalone Windows x64 executable plus
`WebView2Loader.dll`. Neither file is installed into the Dwarf Fortress
installation, and the executable does not depend on where it is placed: the
only path DFC derives from its environment is the mod directory, which comes
solely from `dfhack.getDFPath()` over core RPC. There is no Steam Workshop
integration, no code signing, no automatic executable update, and no
cross-platform build. Updating DFC means replacing the executable.

**User installation procedure.**

1. Put `dfcompanion.exe` and `WebView2Loader.dll` anywhere writable, or run them
   in place.
2. Start DFC and Dwarf Fortress in either order.
3. DFC notices DFHack, resolves the installation directory, and compares the
   embedded script set against what is installed. With no scripts installed it
   also reports the missing scripts in the header pill and pauses AI.
4. The install dialog opens on its own and offers Install, Update or Repair.
5. If the user installs, DFC writes the files under
   `<DF>/mods/dfcompanion/`, records metadata, and asks for a Dwarf Fortress
   restart.
6. After the restart, DFC finds the installation current and compatible and
   resumes AI processing if it had paused it.

**Automatic Lua installation and updating.** DFC writes the embedded script set
into `<DF>/mods/dfcompanion/`, preserving the tree structure under
`scripts_modinstalled/`, and records the result in
`<mod>/data/dfcompanion-install.yaml`. Every write requires explicit user
approval; DFC never installs silently. DFC never deletes files it does not
manage: files recorded in the metadata that are no longer bundled are reported
as obsolete and left in place.

**Modified-script handling.** When an installed file's content differs from both
the recorded hash and the bundled content, DFC classifies it `Modified` and
requires a second, explicit confirmation before overwriting. Files whose
provenance is unknown (present but unrecorded) are treated the same way.
Unrelated files in the mod directory are never touched: only paths in the
embedded set or the metadata are considered.

**Troubleshooting installation failures.**

| Symptom | Likely cause | What to do |
| --- | --- | --- |
| Pill says DFHack unavailable | Core RPC is not reachable | Confirm DFHack is running |
| Pill says "DFCompanion mod needs update/install" and no dialog is open | The dialog was closed for this connection | Settings → "Check mod health…" |
| Pill says "Scripts changed" | Local edits or a different DFC version wrote the files | Confirm the overwrite in the dialog, or delete the file and reinstall |
| Install succeeded but the pill says "Restart Dwarf Fortress" | Dwarf Fortress loads mod scripts at startup / world load | Restart Dwarf Fortress |
| Pill says "Script installation failed" | A write was rejected, or the target is not writable | Read the reported problem text; check permissions on `<DF>/mods` |
| Scripts report current but the bridge is missing | Lua is installed but this DFHack has not loaded it | Restart Dwarf Fortress |

## Development workflow

No development-only executable path resolution was added to Lua, no executable
is copied into the Dwarf Fortress installation, and the existing PowerShell
development tools are unchanged and still supported.

**Embedded scripts are captured at build time.** `src/lua_dist.rs` embeds each
script with an explicit `include_str!`. Cargo records those source files as
build dependencies, so editing `lua/**` and rebuilding re-embeds the new bytes.
Editing a Lua file *without* rebuilding leaves the embedded distribution at the
previously built revision. `build.rs` performs no Lua file discovery at all; it
only stages `WebView2Loader.dll` for Windows-GNU targets and embeds the
application icon.

**Ordinary development loop.** `cargo build` produces `target\debug\dfcompanion.exe`.
Run it from anywhere — the executable's location is immaterial. Connect it to the
test DFHack instance the same way a released build connects, then use the normal
UI: DFC detects differences between the embedded and installed scripts, offers
install or update, and asks for a Dwarf Fortress restart. The install path is
profile-independent — nothing in the install code branches on `debug_assertions`.

**Two ways to serve Lua to DFHack.** They can disagree, and it is worth knowing
which one is active.

| | Install into `mods/dfcompanion/` | Source tree on the DFHack script path |
| --- | --- | --- |
| Enabled by | DFC's own installer | `tools/Update-DFHackScriptPaths.ps1` |
| What DFHack loads | The bytes DFC last wrote | `lua/scripts_modinstalled` directly |
| Changing Lua requires | `cargo build`, install, then restart DF | Nothing |
| Takes effect | After a DF restart | At the next DF start (`script-paths.txt` is read at startup) |

Because the source-tree entry is a `+` ("search before") path, it outranks an
installed mod. When both are present, DFHack loads the source tree. If the
source tree differs from the embedded bytes, bridge verification reports the
running bridge as incompatible (`RestartRequired`) while DFC offers to install
its embedded set. Prefer one mode at a time:

- **Fast Lua iteration:** keep the source-tree script path and rebuild DFC only
  when testing the installer.
- **End-to-end install testing:** remove the source-tree script-path entry so
  the mod directory is the only source.

`tools/Update-DFHackScriptPaths.ps1` edits the shared DFHack configuration, so it
affects every session that uses that installation. That behaviour is unchanged
by this work.

## Verification status

**Automated tests, executed.** `cargo fmt --check`, `cargo check --all-targets`,
and `cargo clippy --all-targets` are clean. The library suite passes at 879
passed, 3 ignored, plus binary, integration and doc targets. Coordinator tests
run against a fake DFHack host and temporary directories and cover: detection
pausing on a non-current installation; not pausing on a current one; not
overriding a manual resume; examining once per connection and again after
reconnection; requiring a restart after a write (including across a Check mod
health on the same connection, and always after replacing modified files) and
resuming once the restarted game is current; the modified-file confirmation
path; a failed examination staying visible until the next check; snapshot
filtering and read-only behaviour. Lua bridge probe parsing/compatibility
(including `loaded_set_hash` mismatch), discovery, metadata, file
classification and write planning have their own unit tests. App tests cover
resuming with the spending file not yet loaded and a safeguard-blocked resume
not being reported as resumed.

**Verified live.** Against a real installation (Dwarf Fortress 53.18, DFHack
53.18-r1):
- An older installed set was detected as `UpdateAvailable`, dialog open, AI
  paused.
- Updating wrote the files and record, entered `RestartRequired`, and a
  `Check mod health…` on the same connection kept `RestartRequired` with the
  protocol-version detail and stayed paused.
- After a real Dwarf Fortress restart, DFC reconnected, DFHack had auto-loaded
  the installed `dfcompanion.lua`, the bridge reported protocol 2 with a
  matching loaded set hash, the state became `Current`, and AI processing
  resumed automatically.
- Deleting `mods/dfcompanion/` while Dwarf Fortress and DFC kept running left
  loaded Lua tools working; a fresh install after restarting with the directory
  still absent was offered, accepted, and after the next restart returned to
  `Current` with AI resumed.
- Deleting the directory with DFC stopped, restarting DFC, and accepting the
  offered install when the running game already had the same script set
  reported success, closed the dialog, and left AI unpaused.
- Editing an installed script was detected as `Modified`; confirming the update
  replaced the file, moved to `RestartRequired`, and resumed after a Dwarf
  Fortress restart.
- With a fortress loaded, DFC showed `map-loaded` and `Current` without pausing.
- All 20 `live_game_tests` passed and all seven Lua fixtures passed via
  `dfhack-run`.

## Follow-up

Whether the pause/resume wording should be refined separately to "automatic AI
turns paused" rather than all AI processing.

## Cleanup recommendations

- `tools/Install-DFCompanion.ps1` copies Lua files and binaries into the mods
  directory. The Lua half is superseded by DFC's own installer and the binary
  half by the decision that binaries stay outside the mods directory. Its
  revision is deliberately deferred.
- `tools/Update-DFHackScriptPaths.ps1` remains useful for development because it
  lets DFHack load Lua directly from the source tree.

These are recommendations only. Nothing listed here was deleted or modified by
this work.
