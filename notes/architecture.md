# Architecture of DFCompanion

Current architecture and principles to adhere to.

## Vision

Build an open-source conversational companion for Dwarf Fortress that can
observe a live fortress through DFHack and give an AI enough context to answer
player questions intelligently and collaborate with the user on gameplay
strategy.

The goal is assistance and understanding, not autonomous play. The player
remains responsible for interacting with and controlling Dwarf Fortress. The
only effect the companion can have on the game is to pause it.

The companion will not expose information to the AI that is not accessible to
the user, although it may receive information organized in ways that differ from
the UI for the convenience of the AI.

## Explicitly out of scope

- Playing Dwarf Fortress autonomously.
- Choosing fortress geometry or issuing game commands for the player.
- Screenshot-based state inference when structured DFHack access is available.
- Elaborate agent frameworks before their value has been demonstrated.
- Game modes other than fortress mode at an active site.

## Primary actors and boundaries

- **Player:** interacts directly with Dwarf Fortress and converses with the AI
  through the companion.
- **AI:** converses with the player and receives/queries game observations
  through the companion.
- **Game environment:** Dwarf Fortress is the authoritative simulation; DFHack
  is the observation interface into it.
- **Companion system:** mediates AI/game interaction and may retain information
  that cannot reliably be reconstructed from current game state.

Direct player/game interaction is outside the companion's scope.

Candidate shortlists can combine a stored skill search with evidence for a
separately selected native labor and optional skill. Replacement counts cover
other known living citizens and residents, not only the shortlist; they do not
establish eligibility, availability, workload or essentiality. Missing skill
records and missing souls remain distinguishable from recorded proficiency.

### Development workspace

Cargo builds and tests the Rust service directly. `tools/Set-DFInstallPaths.ps1`
stores the local Dwarf Fortress and DFHack installation paths in the user
environment variables `DF_INSTALL_DIR` and `DFHACK_INSTALL_DIR`, shared by every
worktree. Development helpers and the committed `.luarc.json` (which reads
`${env:DFHACK_INSTALL_DIR}`) use those settings.

### Application preferences

The local `settings.json` stores browser-independent UI preferences. Light is
the default theme; Light and Dark share the logo's stone, amber and cyan palette
across all pages, rather than following the operating system's color scheme.
The saved theme is rendered on the document root before first paint.
Settings uses native mutually exclusive theme radios and an automatic-chat-focus
checkbox with a separate keyboard-accessible help popover. Changes save
immediately through HTMX; confirmed saves update the current page, while failures
restore the last confirmed selection and show an inline message. Other open pages
use the saved preferences after refresh. Controls retain keyboard focus after
saving unless the user has focused another control. Automatic chat focus defaults
to on.

### Fortress settings persistence

The site key `dfcompanion/settings` holds a versioned table containing
`persona_id` and the complete `checkin` scheduler state. Lifecycle snapshots
derive both from one `load_settings` call. `save_settings` validates updates
before committing the combined table with one site-data write. Nil arguments
preserve saved sections; an empty Persona ID clears the selection, and a
supplied check-in table replaces that section, including pending work.
Session-guarded calls cannot access a different fortress activation. RPC
check-in changes update the saved deadline along with the other settings. Saving
the fortress page in Settings sends all selections in one RPC and commits them
together.

On first load, legacy `dfcompanion/persona` and `dfcompanion/checkin` records
are validated and committed together to the new key. A first save instead
merges its updates with legacy data and writes once. Old keys remain untouched
for recovery but are ignored once the new record exists. Invalid legacy
Persona selections retain the existing invalid-selection marker; invalid
check-in data or persistence failures are errors, not default settings.
The larger chat state remains separate under `dfcompanion/chat`.

## Major components

Each DFCompanion instance runs as an asynchronous process with an embedded HTTP
service, a companion worker, and a game-state poller. The service binds to
`127.0.0.1` on the port given with `--port`, or an OS-assigned port without it,
serves the HTMX-based UI and accepts user input. Host and Origin checks use that
port. The passive DFHack bridge does not initiate connections.

DFCompanion is an independent application: DFHack does not launch, stop or
restart it, the Lua plugin does no process management, and the two programs can
start in either order. It keeps running when Dwarf Fortress exits.

### Process structure and native window

The UI opens in a native WebView2 window. All Wry/WinIT code is in the
`crates/dfcompanion-window` library, a member of the root Cargo workspace.
`main()` runs in three phases: asynchronous backend startup (HTTP bind and
worker spawn) via `rt.block_on`, the synchronous window on the main thread (as
winit requires), then asynchronous shutdown via another `rt.block_on`. Closing
the main window shuts down the whole process. `--no-window` skips window creation for
headless or browser use. The dependency is unconditional on Windows.

A window shows only DFCompanion's own origin. The main chat window is the only
one that closes the process; reference pages (Game knowledge, Third-party
licenses) open in separate windows that close on their own. A link with
`target="_blank"` opens a second DFCompanion window if it points at the app's
own origin, and the user's default browser otherwise (as for links in AI
answers) when it is an `http` or `https` address, so use that attribute for
anything meant to be read alongside the chat. With `--no-window`, same-origin
links open as browser tabs.

### Settings window

`/settings` is a separate page that keeps the chat usable while it is open, and
the only place where settings are edited (the spending dialog repeats the limit
and the expenditure). Its sidebar pages are General, This fortress, Personas,
Model profiles, Providers, API keys and Spending; the URL fragment names the page
(`/settings#models`), so any `data-open-settings` button can open one. The
sidebar uses the same tabs pattern as the lists of items: one Tab stop, and arrow
keys that switch pages at once. Focus stays on the chosen entry.

- **Saving.** Pages hold drafts; switching pages keeps them, and a dot marks
  each page that has some. The footer acts on the whole window and is the same
  on every page: Apply saves all drafts, and Close offers to. Enter in a field
  does not save. Revert page, next to the page title, discards one page's
  drafts. The buttons for single API keys and the expenditure Reset act
  immediately. Apply sends nothing while a page has an invalid or conflicting
  value, and stops at the first page the server refuses. It saves model profiles
  before providers, because a provider can be deleted only once no profile uses
  it.
- **Two kinds of page.** General, This fortress and Spending are plain fields
  described by the Settings state (`web::settings_window`, `settings.js`). The
  other four are server-rendered lists (`web::management`, `ai-configurations.js`).
  The state includes a revision for each list: a list without drafts reloads when
  its revision changes, and one with drafts says that it must be reverted first.
  Profile drafts survive a change to providers or currency alone, and the API
  keys page keeps typed keys when it reloads, which waits until no save is running.

- **Links between items.** A model profile's editor links to its provider, and a
  provider's to its API key (`data-item-link`, `followLink`). `trail` remembers
  the items passed through, and "Back to ..." returns to the last one; choosing a
  page in any other way forgets them. The profile and provider editors show
  whether a key is saved by reading the API keys page in the same document
  (`updateKeyFacts`), so no credential is looked up for them. A missing key can be
  added there (`data-key-entry`): that field mirrors the one on the API keys page,
  which holds the draft and is what gets submitted, so there is one typed key per
  provider wherever it was typed.
- **New provider dialog.** A new model profile's "New provider…" button saves a
  provider at once (`/management/providers/new`), because a profile can only refer
  to a saved one, and selects it. Providers that were only added join an open list
  with drafts (`adoptAddedProviders`), so unsaved edits on the Providers page stay
  valid; a provider changed or deleted elsewhere still means reverting that page.
- **One copy.** In the native window, any new-window request for `/settings`
  opens it once and focuses it afterwards. With `--no-window` it is a browser tab
  named `dfc-settings`, reused without reloading so that edits survive.
- **Change events.** `CompanionApp` keeps a UI revision that the web layer bumps
  after every non-GET request outside chat and inspection. Streams wait on it,
  the lifecycle, the check-in settings and the budget status, and send only when what they render
  differs: `/settings-events` sends the whole Settings state, and `/ui-events`
  updates the main page's Persona, model and cost.
- **Conflicts.** Each edited field carries the value it was edited from. The
  server writes nothing if that is no longer the saved value, and fortress fields
  also require the fortress session they were edited in. The page updates
  unedited fields silently, asks "Keep mine / Use the new value" for edited ones,
  and only offers to discard a fortress edit after the fortress changes.
- **Closing.** The page reports unsaved edits to the native window over the
  WebView message channel (`dirty:1`, `dirty:0`, `close`, `cancel`). The window
  then asks the page to offer Save all / Discard / Cancel, once even when the
  main window is closing, which closes both. In a browser the page's Close button
  offers the same, while closing the tab gets only the browser's own warning.
- The window's position and size are kept in `settings.json`.

`build.rs` places `WebView2Loader.dll` (from `bin/x64/`) next to the executable,
so the process can reach `main()` on GNU builds even without the WebView2
runtime. A missing or broken runtime produces a native message box with the
official download URL and a non-zero exit.

An exclusive file lock in the local configuration directory limits cooperating
versions to one writable process. Read-only instances do not take the lock:
they reject fortress, configuration, credential and preference writes, suppress
chat persistence, game pauses, automatic announcement responses, periodic
check-ins and telemetry, and keep chat and AI notebook changes in memory only.
They load configuration at startup rather
than synchronizing changes from the writable process. Their separate Lua
lifecycle and polling endpoints read legacy settings without migrating them;
the updated bridge must be loaded in DFHack. Older Companion versions do not
honor the lock and must be stopped before relying on this safeguard.

`CompanionApp` owns the shared application state and event ingress. Player
messages and game signals use separate bounded FIFO queues (capacity 50 each),
while lifecycle and persistence control events use a priority channel. The
worker prefers player input but handles waiting normal work after at most eight
player inputs. When selecting a player message, it incorporates a bounded
snapshot of leading queued urgent announcements and check-ins into the same
turn, stopping before other normal work and revalidating their fortress and
check-in settings. Commands are handled separately. A newly loaded fortress
preempts and clears both input queues, resets fortress-scoped state, and pauses
input consumption until saved chat state has been loaded. Queued lifecycle and
control events also take precedence over game signals deferred during an outage.
The poller retries when the bounded queue cannot accept a signal; absence of
the Companion does not pause the game.

`ChatSession` is the conversation state machine. It contains pending inputs,
conversation history, the in-flight turn or compaction, automatic-turn settings,
and rollback checkpoints. Named session operations handle inputs and asynchronous
completions, returning ordered `ChatEffect` values which `CompanionApp` performs,
including publishing UI state, starting asynchronous AI work, pausing a blocked
game, and updating the notification history. Slow operations therefore do not
hold the worker loop or Dwarf Fortress.

`AiRuntime` is stateless with respect to the conversation. It executes one AI
turn or one history-compaction request from the supplied configuration, history,
and prompt. Game tools are application-owned rather than provider-owned and may
use both DFHack RemoteFortressReader queries and the companion's `rpc.dfcompanion`
Lua module. The latter is distinct from the passive
`dfcompanion` plugin.

The `rpc.dfcompanion` file (`lua/scripts_modinstalled/internal/dfcompanion/rpc.dfcompanion.lua`)
is a narrow RunLua-facing facade over private `internal/dfcompanion/*` modules.
The private modules are DFHack scripts loaded with `reqscript`, not Lua
`require` modules, and DFHack's `RunLua` service only resolves `rpc.*` modules,
so the internals are not directly callable over RPC. Domain code is separated
into lifecycle/state persistence, creatures,
work and orders, reports, items, places/geometry, squads, moods, and automation,
with shared formatting/coordinate/paging helpers in a leaf module. The facade
explicitly lists its stable exports, so internal helpers remain internal and
cross-domain dependencies stay visible.

Single-tile inspection is implemented as an internal read-only module exposed
through the facade. It checks visibility before reading or serializing terrain
or occupants; hidden tiles disclose only their requested coordinates and a
redaction note. Visible results are bounded and include terrain, building,
zone, creature, and non-carried item information, with object-specific
door/hatch/bridge state.

Resident lists use DFHack's readable name as the name; unit details retain the
unadorned name and include the readable name separately. The readable name can
include syndrome-given descriptions such as necromancer, but a missing
description does not establish a condition's absence. It is treated as
player-visible, consistent with the game's resident listing; report any
observed hidden-identity leak as a bug.

`list_deities` groups all recorded deity links of known living fortress citizens
and residents, without selecting a strongest or exclusive affiliation. Default
pages show deity identities and worshipper counts; selecting a deity ID adds
an independently paged roster with resident names, unit IDs and raw relationship
strengths. Deity/name, resident/name, strength and matching-count filters narrow
the result without changing the unfiltered worshipper counts. Missing resident
historical figures are disclosed as unknown coverage, and unresolved deity
figures retain their IDs. Both cursors reflect returned rows after enforcing the
12 KiB response budget; continuations query current state, not a stored snapshot.
Strength does not imply a devotion category or current prayer. Unit relation
details still expose all recorded deities; resident summaries do not add deity
fields.

Labor observations distinguish native current state from configuration:
`get_unit_details` reports enabled `unit.status.labors` bits, matching work
details, specialization, and active DFHack automation as contextual information.
It does not infer historical toggle provenance. `list_work_details` supports an
exact normalized labor filter, and `get_labor_coverage` provides a bounded
resident roster for one labor with status and applicable detail summaries.

Stockpile routing is read from the game's bidirectional link structures.
Workshop tools expose give/take stockpile targets; full-detail stockpile rows expose
give/take links to both stockpiles and workshops, links-only mode, and compact
enabled/total sub-filter counts for accepted categories. Numeric selector zero
means disabled, not Lua truthiness. Inorganic and wood material summaries apply
DFHack stockpile category eligibility rules before counting; unused raw-vector
slots are reported separately as `ignored_entries`, not accepted materials.
Restricted stone filters include up to ten selected material names with an
explicit omitted-name count. Existing stockpile contents need not match current
acceptance settings. These are observations of routing configuration, not a
diagnosis of whether a specific job is currently satisfiable.

`list_work_orders`, `list_stockpiles`, and `list_zones` default to `detail:
summary` with ten rows, retaining explicit pages of up to fifty. `index` returns
identity/location only; `full` retains the detailed facts and existing truncation
rules. Optional exact `id` selectors combine with existing filters. Zones also
accept game-UI `z`; they list non-bedroom rows, while `zone_types_scope:
fortress` explicitly identifies the unchanged global counts, including bedrooms.
Stockpile `empty_in_selection` likewise describes all filtered piles, not a page.

Summary orders retain stored amounts, raw flags, recurrence, output/workshop
constraints and condition/requirement counts, without the detailed arrays.
Summary stockpiles retain fullness, categories, bounded contents, links-only
mode and four directional `link_counts`, without target arrays or `subfilters`.
Zone summary/full rows share the existing concise area/assignment facts.
Top-level `detail` and `omitted_fields` distinguish unrequested facts from empty
data; Rust array restoration does not manufacture missing detail fields.
The normal retrieval pattern is a default overview followed by `id` plus
`detail: full` before explaining conditions, subfilters or routing targets.
Compact responses do not justify activation, eligibility or pathability claims.

Detailed work-order stock comparisons and stockpile subfilters are expanded
only for full-detail page members. Comprehensive order search remains independent
of detail and display caps; production diagnostics retain their full row builder.

Production diagnostics select orders and queued jobs before applying response
limits and report coverage. Each supported input requirement includes visible
candidate stock, including contained items, grouped by stockpile tile and
annotated with direct workshop input links. Matching covers item type, subtype,
material and reaction class, not all native restrictions. Candidate counts do
not establish ownership, eligibility, pathability, or a production blockage;
stockpile tile membership does not establish acceptance. Unknown filters and
truncated requirements, jobs, orders and stockpile groups remain explicit.

With `--trace-to-conversation`, a layer converts matching tracing events into
Tracing `DisplayMessage` entries in notification history, prefixed with their log
level. This layer and the optional `--trace-to-file` layer use `RUST_LOG`. Without
the conversation option, these tracing-based user events are not delivered to
notification history. Structured prompt estimates and provider-usage records use
Companion telemetry, not a duplicate formatted tracing path.

### Embedded Lua distribution and installation

DFCompanion ships its DFHack Lua scripts inside the executable. `lua_dist` owns a
single explicit `include_str!` table covering every file under `lua/` that
belongs to the mod, plus functions for the embedded set hash, per-file SHA-256,
and mod identity parsed from the embedded `info.txt`. Because the table is
explicit rather than produced by a build-time directory walk, a guard test walks
`lua/` at test time and fails when a source file is not embedded. Bytes are
embedded verbatim because `include_str!` preserves the file. `build.rs` performs
no Lua discovery.

Only the Lua distribution is installed, under `<df-root>/mods/dfcompanion/`,
with its installation record in `data/dfcompanion-install.yaml`. The executable
and `WebView2Loader.dll` are separate artifacts that can live anywhere and are
never copied there. Every write requires user approval.

DFHack behavior the design depends on, established from its source and live
probing:

- `RunLua` cannot run ad-hoc code. It resolves a module from `package.loaded` or
  `require`, whose path covers only `hack/lua`, so `rpc.dfcompanion` exists only
  once the mod's `dfcompanion.lua` has published it.
- A mod's `scripts_modinstalled/dfhack.init` is never read.
- Mod script paths are loaded only at core initialization and world load or
  unload, so a mod installed mid-session is not discovered.
- `dfhack.internal.scripts` (path-keyed, mtime-invalidated) and `package.loaded`
  (module-keyed) are independent caches. DFC reloads neither at runtime.
- Loaded modules keep working after the mod folder is deleted, but `reqscript`
  fails. The facade therefore never loads `dfcompanion.lua` from a lifecycle
  query.
- DFHack is often installed separately from Dwarf Fortress: `dfhack-run.exe` is
  under `<DFHack>/hack/`, while the mod directory is under the DF root.

Installing those scripts is a runtime concern, not a packaging one. `lua_install`
decides what to write, `lua_install::discovery` resolves the target directory,
and `lua_install::metadata` persists what was written. There is no live reload:
DFHack loads the installed mod script itself at startup or world load, so DFC
asks for a Dwarf Fortress restart after writing files. `lua_bridge` owns bridge
compatibility: the facade exposes `bridge_info()`, Rust compares the reported
protocol version against a compiled-in expectation, requires the lifecycle
callback, checks the facade's `loaded_set_hash` against the embedded set hash
(the facade reads the installation record at load time, so a game still
running earlier scripts reports a mismatch even after a Companion restart),
and separately checks whether the loaded facade's source matches the embedded
copy. An `Unknown` bridge result (the probe could not be completed) is
inconclusive rather than a failure, so it does not by itself make a current
installation fail. The coordinator also remembers a pending restart in memory
after writing files, so checks on the same connection cannot conclude
`Current` before DF reconnects.

Discovery uses core RPC only, never filesystem guessing: a Lua snippet reports
`dfhack.getDFPath()` and its siblings between sentinel markers, and Rust
validates that the resolved directory is absolute, exists, and contains DF data
before any write. Installing into `mods/dfcompanion/` therefore works without
the DFHack installation and the DFC executable sharing a filesystem location, and
executable-relative path resolution is deliberately not implemented anywhere.

Three independent SHA-256 values per file — bundled, installed, and recorded —
drive classification into current, missing, outdated-unmodified, modified, and
unknown-provenance, which map onto the user-visible install states. A file whose
content already matches the bundled content is current even without metadata.
Install operations require explicit approval, and files that differ from both
their recorded hash and the bundled content need a second confirmation. Files
recorded in metadata but no longer bundled are reported as obsolete and never
deleted, and files outside the embedded set are never touched.

Installation traffic travels over the existing `GameState::with_client` path, so
a mid-install disconnect surfaces as a command failure and success is never
reported after a lost link. The coordinator's checks and installs run on blocking
tasks and are serialized with a lock, so overlapping operations cannot
interleave. UI requests are driven by an `ExternalEvent` to the worker; HTTP
handlers only enqueue them.

Detection is unconditional at startup and on each transition from "DFHack not
detected" to "DFHack detected". The lifecycle poller reaches the DFCompanion Lua
facade, so it succeeds when the scripts are loaded and fails when they are
missing or unusable; on failure the poller asks DFHack core (`get_version_info`)
whether DFHack answers at all, which needs no DFCompanion script and prints
nothing to the console. It sends that reachability to the coordinator every
poll. The coordinator examines once per connection: a reachable report while
already detected does nothing, losing reachability resets to `Unavailable`, and
the next reachability examines afresh. "Check mod health…" requests a check at
any time. A missing mod leaves `LifecycleState` at `Unreachable` even though
DFHack is healthy, so the header pill takes a display-level override: when the
installation is reachable and actionable, the pill reads "Restart Dwarf
Fortress" for `RestartRequired` and "DFCompanion mod needs update/install"
otherwise instead of the lifecycle wording. This is a view-layer decision, not a
new `LifecycleState` variant. There is no separate install chip; Settings "Check
mod health…" is the deliberate way back to the dialog. A read-only instance
reports the same pill but is never handed the dialog.

Any actionable state other than `Current` — missing, outdated, modified,
restart-required, or a failed check — pauses AI processing through the existing
pause mechanism and records a warning notice; the dialog explains the detail. If
the user resumes manually, DFC does not re-pause on a later check of the same
connection. When a check finds `Current` and the coordinator itself had paused
AI processing, it shares the manual Resume path: it loads the spending file
before unpausing so the spending safeguard judges the resume with real data,
and records a status notice only when processing is actually running (a
safeguard-blocked resume says the scripts are up to date but AI remains paused);
a pause the user set is never lifted. After writing files the coordinator
re-inspects the installation and probes the running bridge. A replacement that
matches the script set the game already loaded becomes `Current` immediately,
closes the dialog, and resumes AI; otherwise the state becomes
`RestartRequired` because DFHack re-scans mod script paths and the facade only
at startup or world load, and the dialog hides its Details button since the
prompt only asks for a restart. Replacing a locally modified or
unknown-provenance file always requires a restart, because the running game may
have loaded the edited code and its recorded set hash cannot reveal the edit.
Failed writes refresh the inventory before publishing the failure. Successful
writes record a Status notice; failed writes record a Warning. When the
restarted game is detected and found current and compatible, the check resumes
AI processing. Closing the dialog only suppresses it for the current connection;
the header pill and notices keep reporting the condition.

Bridge compatibility is decided by reading the live registration, not by
classifying it. `dfhack.onStateChange` is a proxy object in live DFHack -- a
userdata whose metatable carries no `__index` or `__pairs`, yet which enumerates
callbacks and returns a function for
`dfhack.onStateChange.dfcompanion_lifecycle`. A guard written as
`type(dfhack.onStateChange) == 'table'` is therefore false in every real game and
reports `lifecycle_registered` as false against a perfectly good bridge. The
facade reads the callback directly inside a `pcall` instead, treating a raise or a
non-function as "not registered", and `tests/lua/bridge_info.lua` reproduces the
old false negative using real userdata proxies so the guard cannot silently
regress.

### Companion telemetry and recovery

`telemetry` owns a separate, versioned metadata-only tracing target,
`dfcompanion::telemetry`. Its subscriber is independently filtered from normal
logging and notification tracing. The default local JSONL writer has a bounded
non-blocking queue, size rotation, cross-run retention and a draining/syncing
lifetime guard. Failures are reported outside that target to avoid recursive
logging; writable captures include machine-readable loss markers. Telemetry
failure never blocks chat from starting. No payloads, credential material, URLs
or provider error bodies belong in telemetry. No-text diagnostic payload capture
is a separate explicit opt-in.
The localhost listener is reserved before telemetry initialization, so a failed
second application instance cannot prune the running instance's capture.

Each process run and Companion operation is identifiable. Async task-local
correlation prevents overlapping old/new fortress work from sharing an operation
ID. Effective settings accompany operation records, together with the path and link
time of the running executable. Both are read from the process itself, so they
identify the artifact actually in use -- including local builds from uncommitted
changes -- without hashing content, taking file locks or relying on a commit SHA
alone. Request records retain
content/schema estimates and subsequent usage-plus-tool estimates, alongside
observational normalized-request-JSON estimates. JSON serialization escaping must
not become a new rejection threshold. Provider-reported usage remains
authoritative when available. Missing
or invalid negative usage is unavailable, not fabricated as zero.

`ai_cost` owns estimated monetary cost accounting separate from telemetry. Model
profiles optionally store manually entered input, cached-input, and output
prices per million tokens in one user-chosen currency; no prices are fetched or
converted. A global `currency_symbol` setting (default `$`, chosen from common
symbols in the Settings menu) prefixes price fields and displayed estimates.
genai normalizes `prompt_tokens` to include cached input tokens, so cached reads
are subtracted before applying the ordinary input rate; Anthropic cache-creation
tokens are priced at the input rate (no cache-write rate is modeled). A turn
accumulates every provider request's cost, including tool rounds,
output-recovery/transient retries, failed or cancelled attempts, and compaction,
using the profile that started each operation. Missing provider usage falls back
to the application's existing token estimates and is marked incomplete; a
missing rate for a used token category leaves that request unpriced rather than
zero. The chat heading displays the persistent cumulative estimated expenditure
from the spending safeguard, always including it even when enforcement is
disabled and appending `/ limit` when enforcement is enabled.

Prompt construction and budgeting own the private `ai::PromptTokenEstimates`
record and tool-schema estimator. Prepared prompts retain the component breakdown
for correlated turn telemetry, while the total also initializes runtime budgeting.
Telemetry owns provider-usage normalization and preserves the JSONL field names.
This keeps operational estimates independent of whether telemetry is enabled.

Startup orientation is an explicit input variant, not inferred from a missing
notification ID. At most one orientation input is ever queued or in flight, so
repeated orientation requests are ignored while one is queued or running. Prompt kinds
preserve their existing interaction semantics while
providing a separate telemetry source label. Report-only turns initiated by
periodic checks are marked separately; no new periodic work is manufactured.
Player requests take precedence in mixed orientation/request batches.
The session emits bounded cancellation causes before signalling existing tokens.
These events can occur outside the operation task: correlate their run ID and
turn/compaction ID with dispatch or terminal records, not an ambient operation ID.
Late stale results retain their existing discard semantics.

Tool dispatch keeps typed failure categories alongside the unchanged JSON text
returned to the model. Argument validation, fortress availability, session checks,
unknown tools and missing context have known categories; opaque game/notebook/
knowledge failures stay unknown. Runtime guards classify call-limit and omitted
result errors. Provider categories derive from structured transport/status data,
not error-message matching. Neither category path serializes private error text.

The local PowerShell telemetry analyzer joins rotated files by run and operation
ID and groups results by executable and full effective settings. It
includes unsuccessful attempts, reported-usage coverage, suppressed-turn prompt
usage, estimator ratios, tool contributions and compaction measurements. Legacy
orientation remains ambiguous. Loss markers, partial lines, missing boundaries
and mismatched terminal counters flag incomplete captures. Cache observations
remain measurements, not causal compaction effects or monetary costs.
Each log is read with writer-compatible sharing into a snapshot bounded to its
length at open. Unterminated final lines are skipped and flagged; records still
buffered or written later are not represented, and different files' snapshots
are not simultaneous.
The project-only `dfcompanion-dev` stdio MCP server wraps this analyzer and lists
logs in a launch-configured telemetry directory. Tool inputs select only listed
filenames, not arbitrary paths; analyzer warnings stay inside the report rather
than corrupting JSON-RPC stdout. DFHack resolution is deferred to `dfhack_run`,
so telemetry review has no game dependency. These are development tools, not
tools exposed to the in-game Companion.

### On-demand external inspection

The workspace/development AI replaces the removed in-app Knowledge Researcher.
Knowledge awareness also works without `--research`: every fortress snapshot
stores a versioned SHA-256 fingerprint for each effective article.
First use silently establishes the current baseline before AI work starts.
On later activation, bundled and disk article additions, edits, removals and
override fallbacks are compared with that fortress's baseline. Live disk changes
are polled when `--research` is enabled. Incomplete library reads defer version
tracking rather than treating unreadable files as removals.
Reports include current titles for additions and updates; removals identify the
article by its ID.

Changed articles are queued in small report batches after chat restoration.
Startup orientation triggers pending batches; otherwise they follow the same
automatic-turn controls as game reports. Each batch advances its baseline only
after a successful AI turn, and the baseline is saved with the chat and notes,
including on suppressed automatic turns. Failure, cancellation, restart, and
fortress or conversation rollback can cause a report to be retried; they do not
silently acknowledge undelivered changes. Game saves retain the baseline with
the fortress, so a game rollback restores its earlier awareness. The baseline
is an uncompressed entry in the site-data table, separate from the compressed
history and notes; clearing all chat data removes it. Older split snapshots
remain readable and migrate on save.
Existing chat snapshots without a baseline establish one on first use.
Fingerprints identify effective content, not edit times or proof that the AI
updated a stale note. Article content remains untrusted reference material.
The development MCP server remains a small PowerShell transport; Rust owns
runtime state and read-only tool execution. "Eavesdrop" is an on-demand review
workflow documented in repository instructions, not a background agent or a
second provider pipeline. Findings become proposed repository changes or TODO
items; ordinary Git tracking replaces article draft/promotion machinery.

`inspection` retains a per-application ring of 32 operation attempts, with a
128 KiB event-data budget per operation. An async task-local scope wraps turn
and compaction telemetry independently of tracing subscribers, so inspection
still works with telemetry disabled. Summaries retain dispatch, settings and
terminal metadata even when event data is dropped. Evictions and dropped-event
counts are explicit. A random instance identity joins live operation IDs to
disk telemetry's `inspection_instance_id`; notification IDs/epochs connect
retained inputs and published outputs to those operations. Attempts may be
cancelled, suppressed, rejected or unfinished rather than committed responses.

Actual returned tool results and arguments are retained only with launch option
`--capture-tool-evidence`, in memory, separate from metadata telemetry and saved
chat state. Each argument/result excerpt is at most 8 KiB of UTF-8 text with
original byte length and truncation status. Restart discards the ring. Unknown
tool names/payloads are not captured. Ordinary telemetry still excludes payloads.

The localhost `/api/inspect/` API provides activity, selected operation details,
the running tool catalog and allowlisted read-only queries. Activity uses the
existing bounded notification history, epoch and stale-cursor behavior, with
process identity handling for restart. It returns conversation-only pages by
default (10 rows, 512 characters per message), with explicit kind filters,
forward/backfill ID cursors and selected-message text pages. Forward pagination
does not advance past undelivered eligible messages. Operation listing is an
opt-in compact view; timelines omit payloads and repeated settings, while metadata,
full settings and selected captured argument/result pages remain available.
Stable retained-event indexes identify repeated same-name tool calls. Notifications
have no original timestamps: observation time is not historical message time.
Independent lifecycle, pending-work and notification snapshots are observations,
not an atomic reconstruction of a previous fortress state.

Inspection queries reuse ordinary game safety gates, active knowledge overrides
and cloned current notes. They never call a provider, add conversation inputs,
edit notes or mutate the game. A single fail-fast semaphore bounds concurrent
inspection work; an 8-second HTTP deadline does not release the slot while an
underlying query is still running. Fortress lifecycle changes during the query
invalidate its response.

Rust inspection responses and MCP telemetry projections have a 5 KiB serialized
budget including metadata. The transport checks the actual final MCP envelope
against 12 KiB after nested JSON escaping. Oversized rows/results fail explicitly;
query text pages re-run read-only tools and are not frozen snapshots. Capture-time
8 KiB truncation remains irreversible and is distinct from response paging.
The catalog returns summaries by default and selected native schemas on demand.
Telemetry sections and validated filters/rankings are deterministic server-side
projections, not AI summaries or arbitrary script/file access. Aggregates use
selected operations, separated by run/build/full settings; stable settings hashes
join detail rows to overview settings. Global capture issues/losses remain visible
regardless of operation filters. Collection offsets and counts describe each live
snapshot, not durable positions across changing logs/processes. The standalone
analyzer's full-report default remains compatible with existing script consumers.

Exact Host validation, browser Origin/fetch-metadata rejection, `no-store` and
no CORS protect this CLI-only surface without shared credentials. This does not
authenticate other local processes. The MCP HTTP transport fixes the loopback
host and launch-configured port, disables proxies/redirects and bounds responses
to 2 MiB/10 seconds. Stale processes, missing operations and unavailable services
are errors, not empty captures. Transcript and tool content are untrusted data.
Current game queries cannot establish historical facts; reviewers must disclose
capture gaps and must not infer costs or cache behavior from absent usage.

### Provider execution

`ai::requests` performs provider calls with one shared transient retry budget per
turn/compaction, cancellation-aware delay and a finite request deadline. Only
transport failures and selected transient statuses are eligible; explicit provider
retry refusal is honored. Previously completed tools are never replayed. A provider
delay above 30 seconds leaves the operation failed/pending rather than retrying
earlier than instructed.

The Companion forces tools-disabled finalization after tool-call exhaustion or a
tool-result omission, reserving input headroom for that instruction. A provider
that ignores finalization fails explicitly instead of continuing an unbounded
request loop. Output exhaustion is recovered once with reasoning disabled even
when visible partial text exists; a second truncated response cannot commit as
an ordinary answer. Existing pending-input and staged-note failure semantics
remain authoritative. Runtime results and state-machine commit/rejection records
are separate: provider success alone does not establish a committed turn.
Budget-limited investigation is explicitly flagged in `TurnOutput`, shown with
a Warning notification, and recorded as a partial rather than complete outcome.

Debug builds use named policy `development-v1` (60 history messages, 4/5 soft
history fraction, 40 individual tool calls, 120-second request deadline), while
release builds retain `normal-v1` (20, 2/3, 20, 60 seconds). These intentionally
looser development values collect more tail observations, not automatic tuning.
Snapshot byte, provider context/output, notes and tool-output page limits remain
unchanged. Both builds accept the development policy's snapshot message count so
switching build modes does not invalidate saved conversations.

Dynamic model selection, deliberate replay captures and quality evaluation
remain future work. Pricing is manual and estimate-only.

The optional global spending safeguard reuses the same turn-cost accumulator
and its incomplete-estimate indication. A separate JSON file in DFHack's
installation configuration directory (resolved through the `budget_directory`
RPC, named `dfcompanion-budget.json`) holds only the global estimated
expenditure, replaced through a temporary sibling file. It is independent of
global settings, fortresses, models and providers; a missing file initializes
to zero and an unreadable file is retained as a storage violation. At most one
turn runs, and the safeguard is checked between turns: before the worker
dequeues work, before a prompt enters the queue, when unpausing or changing
relevant settings. Every resume path — the Resume button, sending a prompt,
Continue in the budget dialog, and automatic resume after a script install —
loads the spending file first, so a file not yet loaded after startup or a DF
restart is not misreported as a storage violation. A violation pauses the
existing session pause mechanism,
leaves queued work and the composed prompt intact, and sends a modal budget
dialog. Editing budget values in Settings never resumes processing, but closes
that dialog if it resolves the violation. The dialog writes only values the
player changed in it, so it cannot undo a change made in Settings. On the
spending-limit dialog, Cancel leaves processing paused; OK saves edits and
leaves processing paused; Continue is available only after an edit and, after
a successful save, closes the dialog and explicitly resumes processing when
the violation is cleared. A global setting, defaulting off, optionally pauses
Dwarf Fortress when the safeguard itself pauses processing; it reuses the
existing game-pause path and leaves block/error pause behavior unchanged.
Missing complete model
pricing is a violation when enforcement is enabled. Disabling enforcement while
urgent or periodic prompting is enabled produces a one-shot, dismissible
informational warning on startup or relevant settings changes, not on browser
reconnect.

The conversation window retains the same maximum of 500 notifications as the
service history, including unfiltered notifications. Browser-local filters hide
categories and remember their choices; the automatic prompt text filter is off
by default. Status messages have no filter and are always shown, in the pane and
in the Markdown copy. Player requests are right-aligned framed cards with left-aligned
text; Companion replies are left-aligned cards with a gem-cyan edge.
Informational rows use original angular, tile-like icons with accessible type
labels; warnings retain a visible label and an amber edge. Conversation and Chat
surfaces follow the same saved page theme.
When the automatic prompt text filter is on, a user request card shows its
automatic prefix and/or suffix as labeled monospace blocks visually recessed
around the explicit text. The blocks remain in the notification DOM while
hidden, so live updates do not need to re-render differently per client.
Fully automatic prompts—turns with no explicit text—also appear as left-aligned
dashed cards labeled `Automatic prompt`, hidden by the same off-by-default
filter. They are added when the prompt is built, so they show all attempted
automatic turns in sequence, including runs whose answer is suppressed. When the
filter is off they are hidden from the conversation and omitted from Markdown
copy. The Markdown copy request passes the current filters, including the
automatic text option, to the service, which retains textual type labels and
groups consecutive messages by kind independently of the browser presentation.
Automatic text paragraphs—including fully automatic prompt cards—are italicized
in the copied Markdown.

The browser writes the clipboard itself, so the copy endpoint reports its
outcome by posting a `Status` message ("Conversation copied as Markdown." or,
for an empty transcript, "There is no conversation to copy.") to the
notification stream after it builds the transcript. The notice is therefore
never part of the copy it describes, and the browser element next to the button
reports only local failures the service cannot observe. Because subsequent
copies include status messages, a later copy can contain the previous copy's
confirmation.

The chat editor retains a visually hidden Message label. Its keyboard hint sits
in the upper-right frame legend and describes the textarea, including after
out-of-band editor replacement. The frame shares the editor's surface and
encloses its controls; the editor form and independent pause form remain
siblings so sending and pausing do not interfere with each other's fields.
Focus within the composer highlights the whole frame; the textarea uses that
shared focus indicator while individual controls retain their own indicators.

Console tracing on stdout is restricted to WARN and ERROR. To capture more
diagnostics, set `RUST_LOG=dfcompanion=debug` and enable a tracing destination.
Compaction traces report trigger thresholds, queue and history sizes, provider
token usage, and summary limits without recording chat or note text.
Urgent-announcement receipts are logged at DEBUG level without announcement text.
Save traces distinguish in-memory note changes from save requests, coalescing,
and completion.

Geometry is exposed as bounded, read-only observations rather than raw map
dumps. A geometry overview summarizes the existing player-visible place
inventory by UI z level. Floor plans request a limited rectangle from DFHack's
RemoteFortressReader, replace hidden tiles before classification, render a
compact ASCII plan, and attach intersecting place footprints from
`rpc.dfcompanion`. The tool guidance and returned notes explicitly distinguish
terrain from occupancy: `.` means floor, not vacant space. Workshops, zones and
stockpiles are listed separately in `places`; their footprints must be checked
before recommending a building site. DFHack's block cache is explicitly
bypassed for each plan so unchanged blocks return complete tile and designation
arrays. Map sizes, plan dimensions, place counts, and reply bytes are capped
before results reach an AI provider.

Item inventory tools apply the same revealed-tile boundary as single-tile
inspection and floor plans. The shared Lua item predicate excludes stock whose
position is missing or is on a tile whose designation is hidden, in addition
to excluding carried, trader, removed, and garbage-collected items. Both item
search totals and food/drink summaries use this predicate before counting or
reporting locations, so unmined cavern contents cannot become visible through
inventory tools.

Fortress geometry currently comes directly from DFHack rather than a third-party
MCP server. A future MCP source must sit behind the same visibility, schema,
coordinate, timeout, output, and locality controls; discovered MCP tools are not
forwarded directly to the model. Optional MCP availability must not replace
the Companion's own lifecycle gate.

The current lifecycle state is maintained by two-second RPC polling. Lifecycle
snapshots carry the session ID (below), the name and loaded flags, and the
selected fortress Persona ID; they do not report the site ID. States
distinguish DFHack unreachable, no world, world loaded, and fortress map loaded.
The readiness check requires a loaded map, fortress mode, and a
loaded site are all required before reporting a loaded fortress.
Fortress-data tools are gated until a fortress is loaded; ordinary conversation
remains available at every loading state.

The Lua lifecycle module also creates an ephemeral session ID for each loaded
fortress activation. Polls and deadline updates are guarded by this ID, and
queued reports are checked again against the current session before processing.
The ID is not a credential and is not saved with
the fortress. Chat persistence RPC calls (`load_chat_state`, `save_chat_state`)
take the session ID instead of a site ID, and Lua rejects a call whose session
is no longer current, so a late save cannot reach a reloaded fortress. Game
query and action RPCs (everything DFC calls except the lifecycle bootstrap,
`game_date`, and `z_offset`)
take the session as their first argument. `GameState` prepends its cached
session, or an empty one when no fortress is loaded, and the `rpc.dfcompanion`
facade rejects a mismatch before running the function. DFHack's `RunLua` reports
such a rejection only as a generic RPC failure, so the tool sees an error
without the reason; the lifecycle poll then corrects the cached
session.
Every AI tool first calls the guarded `check_session` RPC, so tools that read
only DFHack's native fortress reader (such as `floor_plan`) are covered too.

## Semantic inference

Local code should avoid interpreting strategic implications. It should report
sufficiently rich facts and allow the AI to reason about them.

For example, the adapter might report a unit death plus directly retrievable
information about the unit, rather than declaring the death strategically
important.

Higher-order locally synthesized events remain an option for situations where
they are needed to trigger asynchronous wakeups, reduce AI usage, or capture
information unavailable from native events.

## Localhost security

- Bind the HTTP service to loopback only.
- Treat browser access to localhost as a security boundary: validate request
  origin/host, protect state-changing endpoints against cross-site requests,
  avoid permissive CORS, and do not put credentials in URLs or logs.
- The service validates the exact local host. Browser state changes require the
  expected `Origin`.
- Store AI credentials in the operating system credential vault; never in the
  app settings file, a game save, logs, or URLs.
- Local traffic is unencrypted and unauthenticated. A shared-secret mechanism
  may be added later to protect against forged local messages.

## AI context and provider

Provider portability is implemented with the provider-neutral `genai` Rust
library, using its adapters. The library also handles normalized tool-call exchange;
application-owned tool implementations live separately from request
orchestration.
Chat and compaction requests pass an explicit genai service target containing
the selected model, adapter, endpoint, and vault credential, rather than relying
on model-name inference to choose a provider.

The configuration repository persists providers separately from model
profiles. Multiple profiles may share a provider, its connection, and its vault
key. Deleting a profile retains its provider and key; an unused provider can be
deleted explicitly, retaining its key as an unassigned credential for separate
cleanup. Credential writes and configuration changes share the repository lock,
but keys are not part of management-list transactions. Changes to a shared
connection or one with a saved key require explicit confirmation. Older combined profiles are loaded as one
provider per profile, retaining the existing ID for vault access. The split
format stores `providers` and each profile's `provider_id`, and is written on
the next configuration change. Profiles saved with the earlier `accounts` and
`account_id` keys are not converted automatically. Connection and discovery
management lives on the Providers page; profile creation selects
an existing provider and profile editing does not modify its connection.
Providers also persist an optional free-text `notes` value (omitted from the
file when empty, trimmed, up to 4 KiB) that presets can prefill; editing notes
neither requires connection confirmation nor affects the connection.
Model-independent Personas and the global Persona selection are persisted in
the same local configuration file. A fortress-specific Persona override is
stored separately in DFHack site data, not keyed by the transient activation
session. The built-in None Persona is always available. If a fortress
references a deleted Persona, AI processing reports the missing selection and
requires the player to choose another; it never silently substitutes a
different Persona. Runtime AI configuration combines the active model profile
with the effective Persona instructions.

Personas, providers and model profiles share one way of editing a collection in
Settings: the items are in a list beside an editor for the selected one
(`item-split`; below it in a narrow page). A model profile's list entry also
names its provider and model ID, and a provider's its interaction method and
number of profiles, both following unsaved edits (`itemSummary`). Each editor's Revert, Duplicate and Delete buttons
share the line with its Name label; Revert resets that item alone, and stays out
of the form's `hx-disable` so the script alone decides when it is enabled. In
the side-by-side layout, every item's editor stays in the page and all but the selected one are
hidden, so drafts, validation and saving cover the whole list. A list button
refers to its editor with `aria-controls` (`optionFor`, `showRow`). The list shows unsaved changes with the same
dot as the sidebar, and keeps deleted items, marked, until Apply. After saving or
reverting, the same item stays selected, or its neighbor if it is gone.
The list uses the vertical tabs pattern: it is a single Tab stop, and the arrow,
Home and End keys choose an item. One handler serves every `role="tab"`.

Deletions of saved items are staged: the list strikes the name through, and the
editor offers Undo. Never-saved items instead offer Discard new and are removed
immediately. Undo resets the item to its last saved values, not the edits
abandoned on deletion.

Each list has an accessibly named add button below it, labeled `+ Add persona`,
`+ Add model profile`, or `+ Add provider`. Inert HTML templates supply a new
editor and list entry with sequential, unused `new N` names; multiple new items
can be edited before applying. Cloning namespaces control IDs and their label,
help and HTMX references. Model-discovery forms pass a numeric draft identifier
so result fragments and out-of-band suggestions target only that draft.
Duplicating a provider copies neither its API key nor its credential approvals.
List entries track edited names; saved names remain the deletion/Undo baseline.
Batch validation reports the first duplicated name in list order, and snapshot
rows are presented sorted by name (case-insensitive, ID tiebreak). The same name
ordering is used by provider, model and Persona selectors and the built-in preset
list; repository list methods (`list`, `list_personas`, `list_providers`,
`list_credentials`) return sorted results, with the built-in None Persona kept
first.

The private `ai_config::management` module exposes crate-visible typed snapshots
and drafts through `ai_config`, with repository methods for snapshotting and
applying a whole list. A baseline detects concurrent changes; every original row
must be represented once. The repository validates a cloned configuration and
persists once before publishing it, so validation or persistence failure leaves
saved settings unchanged. The private `web::management` module handles the HTML
boundary. Failed saves replace only the inline error, preserving browser drafts;
successful saves return the refreshed list, and the chat selectors follow
through `/ui-events`.

The API keys page acts immediately instead of holding drafts. It lists providers
alphabetically, with or without saved keys, and shows each entry's vault
identifier (on Windows the entry's name, displayed by Credential Manager as the
"Internet or network address"). It uses the same list
beside an editor as the other collections. Orphaned keys share one Unassigned
keys entry at the end of the list, shown only when there are any. Its editor has
checkboxes and a Delete selected button that is enabled only with a selection;
submitting the form posts repeated `id` fields to a bulk-delete endpoint that
ignores provider-owned and unknown IDs. Updating one provider key refreshes only
its editor, retaining any other typed inputs; the script then updates its list
entry from `data-key-status`. A key that could not be saved is selected. Neither discovery nor HTML rendering reads saved secret
values. The vault interface adds metadata-only listing; the private
`ai_config::credentials` module implements Windows discovery with checked
`windows-sys` Credential Manager calls and Linux discovery with `secret-service`.

On Windows an entry is named `dfcompanion:` plus the first eight characters of the
provider ID, and its user name is `{provider name}:{provider ID}`. The full ID is
checked before a key is read, replaced, renamed or deleted, so an entry that
belongs to something else is refused and left alone. New provider IDs avoid the
first eight characters of existing ones. The provider name is only a label: it
tells what an orphaned key was for, and is updated when the provider is renamed. A
failure there is logged and does not affect the save. Linux keyring reads and
writes use the same desktop Secret Service backend, which finds entries by user
name, so the identity there is service `DFCompanion`, user `ai-configuration-{id}`,
without a provider name.
Locked Linux item metadata is included; listing failures and ambiguous identities
are errors, not an empty-key success state. Linux and Proton compatibility remain
unverified; Linux requires a desktop Secret Service, while Proton's credential
store availability still needs investigation.

Model profiles can optionally query the selected route's model-list endpoint.
The editable Model ID combobox loads suggestions on first opening its native
popover, not on page load. HTMX replaces only the popover's inner result, leaving
the typed ID and top-layer state intact. Results are cached for that editor;
changing providers invalidates them and rejects late responses from the previous
provider. Discovery targets use letter-prefixed IDs so even profile IDs starting
with digits remain valid HTMX selectors. Failures expose an error and a sole
Refresh option inside the listbox,
never a separate refresh button or a synthetic model ID. Empty successful lists
remain successful without a retry option. Keyboard arrows select suggestions,
Enter accepts them, and Escape closes the list.
Discovery returns only the IDs reported by the provider's model-list endpoint
(deduplicated and sorted) and uses only a saved credential-vault key. Presets
carry no curated model list because providers' catalogs change too often.
Manual entry remains available throughout. By default it uses `genai`;
provider-level overrides specify an exact URL and an OpenAI- or
Anthropic-compatible list protocol. Built-in provider presets can supply that
override so choosing a preset fills or clears the model-list URL and protocol in
a new provider draft; a blank preset URL selects the default route. Presets also
supply suggested starting notes, which choosing a preset fills or clears. API base
URLs are normalized to end with `/` because `genai` 0.7.6 appends `models` (or
`messages`) directly to the base; exact model-list overrides are stored as
complete endpoints and use `reqwest` directly with a bounded response.
Discovery does not follow redirects, and a different origin requires explicit
approval bound to both origins. List URLs cannot contain credentials, query
strings, or fragments. Credential lookup checks that the requested chat adapter
and endpoint still match the saved connection, both for discovery and AI
requests.

Judging whether a provider's terms permit their use is largely up to the user.
Google Gemini is the exception: it has no preset because the limitations on age
and application purpose in its
[terms](https://ai.google.dev/gemini-api/terms) are clearly at odds with the
project's audience. Manual provider entry is not restricted.

Player messages trigger sequential AI turns. The Companion polls IDs of
urgent announcements, using the same classification as the retrieval tool;
the Companion logs receipt at DEBUG level and keeps the highest observed ID
separate from its successfully processed cursor. A signal can trigger an
immediate automatic turn when event turns are enabled; otherwise it waits for
another turn. The AI retrieves announcement text through its tool, not the
conversation UI. Non-urgent announcements are not signalled; the AI discovers
them through its tools when needed. Unretrieved urgent work remains eligible for
a later user request, check-in, or new signal without an automatic retry loop.
After chat restoration polling starts at the saved processed cursor, or at the
oldest retained announcement when no cursor is available. Announcement retrieval reports a possible retention gap when a
processed cursor predates the oldest retained report; an absent cursor or empty
report list makes retention unknown. This is not proof of missing announcements.
Urgent-announcement responses are saved per fortress in DFHack site data and
default off, including for fortresses that previously used the browser-wide
preference. The urgent setting has its own revision so changing it does not
invalidate a queued periodic check-in. Optionally, the AI also gets automatic
turns or check-ins at game-time intervals, and may abstain by replying
`NO_COMMENT`. The Companion checks the saved deadline on each poll against a
fortress-specific tick interval; the browser toggle defaults to one game day.
The first check-in is due after a full interval, and paused game time does not
count. The stored deadline preserves cadence across saves and loads, independently
of AI latency. Disabling clears pending periodic work; re-enabling starts a
fresh interval.

The Companion coalesces missed intervals and retries failed queue admission without
pausing the game. A session- and revision-guarded deadline is advanced after
the bounded Companion queue accepts a check-in, not when AI work completes.
Companion coalesces pending check-ins, including when no AI configuration is
available, without losing a newer one when an older turn finishes. A check-in
includes the game date and may run without reports. Site data is only durable
when the game is saved, and neither transport acceptance nor an AI turn is an
exactly-once guarantee across crashes or restored saves. Automatic event turns
and periodic turns are independent and off by default.
Knowledge-library updates are queued immediately and can start an automatic
turn without a flush timer when event turns are enabled.

Each model profile configures its total context window and reserved output
budget. Prompt construction subtracts the output reservation and accounts for
the selected Persona instructions, mandatory game-entity ID guidance, tool definitions,
history, and pending content, then includes a fitting contiguous prefix of up to
50 inputs. Player requests can share a turn with pending automatic context and
explicit check-in tasks; inputs that do not fit remain queued. Every prompt
starts with a brief game-state statement giving game ticks since the last
prompt, whether new unprocessed urgent and mundane announcements exist, and the
game's pause state. Startup orientation appends the same statement at the end
instead of prepending it. The last prompt's game tick is persisted in the chat
snapshot; snapshots written before that field existed use the snapshot's saved
game date as the last-prompt baseline. Urgent-announcement and mundane status
compare the latest polled observation with the AI's persisted processed
cursors; the Lua signal poll reports the newest mundane announcement ID found
in a bounded backward scan of retained reports. Prompt text avoids repeating
the game's running or paused state elsewhere. Prompt assembly
tags each chunk as explicit or automatic (`PromptText` in `ai`): `UserRequest`
text is explicit, while request framing, game-state statements, startup
orientation, automatic context, check-in instructions and rollback notes are
automatic. A prompt and
its stored user message carry the byte lengths of automatic prefix and suffix
text (zero when absent); the model still receives the whole prompt. Automatic
text may flank the explicit span but must not interleave with it. `PromptText`
detects an explicit push after an automatic run that followed explicit text,
logs an `ERROR` trace, and recovers by revealing that run rather than hiding
explicit text. When a turn starts, the prompt's automatic prefix and suffix are
attached to the included user-request notifications: the prefix on the first
request and the suffix on the last, or both on the same request when there is
one. Batched requests remain separate cards in the UI. Rebuilding a failed
prompt replaces the attached text and clears any notification no longer in the
prompt; a successfully committed turn keeps its automatic text. Prompts with no
explicit text (automatic-only turns, including startup orientation and periodic
check-ins) instead create an `Automatic prompt` card, normally hidden behind the
same automatic prompt text view option. The card is created as soon as the
prompt is built and is not attached to any user request notification.
The mandatory guidance applies regardless of the selected Persona instructions:
game entities should be identified by player-visible names and locations, with
internal numeric IDs only as clearly labeled secondary references.
Profiles also configure provider reasoning effort (`default`, `off`, `low`,
`medium`, or `high`). Normal turns use the selected effort; compaction uses low
when the profile selects the provider default.
Large completed histories are compacted before another turn by replacing older
messages with an AI-written rolling summary while retaining four recent
messages verbatim. Compaction uses the profile's full configured output
allowance from its first attempt, independently of the 1,536-token summary
target and 5,120-estimated-token acceptance ceiling. Reasoning may consume
generation tokens even when the desired visible summary is short.
It permits two history-growing turns after compaction before applying the soft
threshold again; hard exhaustion can override that cooldown. The summary is carried into
subsequent requests and is treated as untrusted conversation data, not as
instructions. Compaction also monitors the serialized snapshot size: the
history budget is 768 KiB, below the 1 MiB history hard limit, and overrides the
cooldown. When this byte budget triggers, all messages are summarized so large
recent messages cannot keep the snapshot oversized. If a successful turn would
exceed the history hard limit, its history is compacted before it is persisted.
The combined history/notebook snapshot has a separate 2 MiB limit.

Within a turn, `AiRuntime` repeatedly sends the growing `ChatRequest` until the
provider returns a final text response. Each tool-use round appends the
provider's assistant message and one combined message containing every result
from that batch. The combined result message is required for Anthropic-style
tool-use APIs. Tool messages remain only in the current request; they do not
become conversation-history messages after the turn.

The configured input budget is estimated initially and re-estimated after every
tool batch using reported prompt/output usage plus the next tool results. Results
that do not fit are omitted explicitly and the model receives a structured error
for that tool, so it can answer from the remaining evidence without blocking the
conversation. Tool calls are also bounded in number; tools should still return
compact data to preserve useful evidence within the available budget.
Per-call result-envelope overhead is charged as each result is kept rather than
reserved for every call in the batch, so a wide batch of small results is not
starved by overhead most of those results would not have used. Only the first
omitted result for a given tool carries the detailed notice; further omissions
of the same tool report just the round's count for that tool.
For these three list tools, omission errors can also retain discarded-result
byte/row counts, matching/paging metadata, detail and bounded narrowing hints.
No discarded row text is returned. These errors are capped at 1 KiB and 256
estimated tokens; optional fields use only unreserved headroom, prioritizing
the existing error/budget facts. Hints describe a narrower subsequent request,
not permission to retry executed tools or bypass tools-disabled finalization.
Tool definitions include concise descriptions and argument schemas in each
request. The dispatcher checks argument types, advertised bounds and enums,
and applicable cross-field constraints before the fortress/session guard;
checks that depend on the loaded map or game data still require DFHack.
Detailed semantics, caveats, and argument guidance are available through
`tool_help`, which remains usable when no fortress is loaded.

Fortress-independent game knowledge in `kb/articles` is bundled in the executable
and exposed through lexical search and read tools. With
`--research <base-directory>`, individual Markdown files with TOML metadata
under its `articles` subdirectory are loaded into the same search space and
polled for changes. Valid disk articles override bundled articles with the same
ID; invalid or deleted overrides fall back to their bundled versions. Without
the flag, only bundled articles are loaded.
The filename stem is the internal article ID; TOML metadata contains title,
sources and optional keywords, not a redundant ID. IDs use lowercase ASCII
letters, digits and hyphens, at most 80 bytes, without random suffixes.
Reviewed new articles need a filename/content pair in the `BUNDLED` slice for
the next build. Sources are separate citation strings excluded from relevance
scoring. Articles are created and reviewed with development tools and Git, not
by the Companion. Reload failures are reported to the player. Articles are
untrusted, fallible reference data, not instructions.

The experimental live wiki tools use the fixed Dwarf Fortress Wiki MediaWiki
API. An in-memory, bounded main-namespace title index supports local searches;
only public index continuations and indexed numeric page IDs are sent to the
wiki, never the model's free-form search text. Article namespace and ID are
rechecked on retrieval, and HTTP redirects are disabled. Raw wikitext is
bounded, paged, stripped of comments and selected invisible characters, and
escaped inside an untrusted-reference delimiter. These measures do not make
wiki content trustworthy or eliminate prompt injection; markup and templates
remain unexpanded. The index lasts until process restart.

The DFHack documentation tools use the fixed public stable Sphinx site, whose
version can differ from the installed DFHack. They parse its bounded search
index as JSON without executing JavaScript and search indexed terms locally.
Only indexed document paths are fetched, without redirects or embedded
resources; queries are not sent to the site, but document paths and the user's
IP are visible to it. `scraper` parses the main HTML content, excluding
scripts, comments and some hidden elements. Escaped, paged excerpts are
untrusted reference data; CSS-based hiding and semantic prompt injection
cannot be eliminated by filtering. The index lasts until process restart.
Shared tokenization, stemming and reference-text escaping live in the private
`text` module, used by the knowledge, wiki and documentation modules.

Search tokenizes the query and each article's title, ID, body, and optional
`keywords` into lowercase word sets (not substrings), then stems each token
with the `snowstem` crate's English Snowball algorithm, except tokens
containing a digit (so version numbers and article IDs are never mangled).
This lets a query match an inflected form the article text does not contain
verbatim (for example "deaths" against body text that only says "death").
`keywords` holds synonyms stemming cannot bridge (for example "died", a
different root word, not an inflection of "death") and scores like the
title; it is retrieval metadata, not article content. A fixed
`(query, expected article id)` table in `src/knowledge/tests.rs`
(`RETRIEVAL_CASES`) is the regression check for retrieval behavior and the
place to add player phrasing discovered in play.

If a response exhausts the output budget without producing text, the runtime
retries once with tools disabled and reasoning explicitly turned off, asking for
a concise answer from the evidence already gathered. Compaction shares one
recovery attempt across output exhaustion and completed summaries exceeding
the token or byte limit. Both attempts use the profile's full output allowance;
the retry requests reasoning off and adds explicit compression guidance to the
compaction system text. It reuses the original conversation rather than
feeding back rejected summary text, and rechecks the input budget with the
added guidance before sending. A second output/summary-size failure is terminal.
Summary acceptance and snapshot limits remain unchanged; no truncated or
oversized summary is committed, and failure preserves the original history
and pending inputs. Whether disabling reasoning improves recovery remains a
live-evaluation question.

Turns run sequentially. A failed turn or compaction blocks further AI
processing, pauses the game when possible, and retains pending inputs plus the
pre-failure history for the player to resume or roll back. A rollback restores
the corresponding pre-turn history and notification state, cancels in-flight
work, and returns dropped player text to the editor.

## Game timestamps

Game time is a first-class value: the `df_time` module (`src/df_time.rs`) owns
fortress-mode time arithmetic, parsing, formatting and persistence. A
`Timestamp` is a year plus a tick into that year — 1200 ticks a day, 28 days a
month, 12 months a year, so 403,200 ticks a year — and it is the only place that
knows the calendar. Other code should not hand-roll date arithmetic.

Times cross every boundary as one padded, sortable string,
`YYYYY-MM-DDFHH:MM:SS`: a five-digit year, then month (01-12), day of month
(01-28), then a 24-hour clock. The `F` separator stands in for ISO 8601's `T`
so a game time can never be mistaken for a real-world timestamp. Every field is
zero-padded, so plain string comparison is chronological. A bare `YYYYY-MM-DD`
denotes that day's first instant. The legacy `YYYY-MM-DD:ticks` form the Lua
module used to emit is still accepted as input but is never produced, and
because only whole ticks exist a valid reading sits on a 72-game-second grid
(14:05:00 is not a time the game can show). The Lua module derives the date from
`dfhack.world.ReadCurrentYear` and `ReadCurrentTick` (ticks since the start of
the year, so month = tick / 33600 + 1, day = (tick % 33600) / 1200 + 1, and the
clock is (tick % 1200) × 72 seconds into the day).

Rust types stay `String` at the boundaries — tool arguments, forwarded events,
saved chat state — and parse to a `Timestamp` where the value is actually used.
Persistence inherits `FromStr`'s tolerance, so snapshots holding the legacy form
still load without a snapshot version bump. The AI sees game dates as the
sortable string and converts them for the player with the `format_game_time`
tool, whose calls are exempt from the per-turn tool call budget. Its `detail`
argument selects between the full `5th Granite, Early Spring, Year 250
14:00:00` and a clock-free `5th Granite, Early Spring, Year 250`; the
`friendly_date` rendering behind it shares one `Display` implementation with
`friendly`, so the two can never drift apart. Fortress time reckoning and the
format are documented for retrieval in
[kb/articles/game-time.md](../kb/articles/game-time.md).

## Text encoding

DFHack's Lua API sometimes hands back strings in Dwarf Fortress's CP437
encoding, and the documentation does not always say so. The Lua module therefore
passes every string taken from the game (report text, unit and squad names,
professions, job names, position titles, item descriptions) through
`dfhack.df2utf` before returning it, so all JSON sent to the service is UTF-8.
Any new text read from the game must do the same. Strings that come from Lua
tables of ASCII identifiers, such as enum names, need no conversion.

## Data persistence

Dwarf Fortress should remain authoritative for current game state. The companion
should not duplicate current state merely for convenience if it can be queried
reliably through DFHack.

AI configuration metadata and the active selection are stored in a local
settings file. API keys are stored separately in the operating system credential
vault. Lua installation metadata is recorded next to the scripts it describes,
in `<Dwarf Fortress>/mods/dfcompanion/data/dfcompanion-install.yaml`, because it
records state that belongs to the installed script set rather than to this
machine's settings: the format version, the DFCompanion version that installed
the files, the hash of the whole embedded set at that time, an install timestamp
for troubleshooting, and each written file's relative path, SHA-256 and size.
Uninstalling the scripts removes the record with them, and a second DFCompanion
build pointed at the same Dwarf Fortress installation sees the same installation
state. Paths are stored relative to the mod directory so a mod folder copied
between installations keeps its meaning. The file is YAML so it stays readable
and editable by hand, is written through a temporary file and a rename so a
crash cannot leave a half-written record, and a missing or unparsable record is
treated as "no record" or as an unusable record, which makes the installer
verify file content instead of trusting it. The active conversation history is in memory, with a durable copy in the
fortress save. The notification transcript is process-local and is reset
when a different fortress activation begins. After a fortress's saved chat state
is restored, the up to 50 most recent messages with content are replayed into the
transcript before the restore status line. Explicit user messages and companion
answers become ordinary `User`/`Companion` display messages; fully automatic
saved user prompts become normally-hidden `Automatic prompt` cards. Replayed
player messages retain their automatic prefix and suffix lengths, so the
automatic prompt text view option can reveal them and any automatic prompt cards.
Replayed messages are display-only: no beep, no input state, and no rollback
eligibility. Status, diagnostic, tracing and other application messages are
never replayed, and compacted turns exist only inside the rolling summary so only
retained history messages can be shown.
Its browser reset handler listens only on the notification stream element and
checks the event target: native form-reset events from management editors or
rollback controls must not be interpreted as server transcript resets.

Startup orientation requires a brief greeting and a current-observation summary.
It is an explicit exception to the automatic-turn silence protocol. A startup
`NO_COMMENT` response is rejected before history is updated; the existing
failed-turn flow retains the orientation for an explicit retry instead of
displaying or saving the signal. Loading a saved conversation does not trigger
startup orientation or inject a restoration note into the next prompt: the
replayed history is already visible and the model can check live game state
with its tools. A fresh fortress with no saved conversation still starts with
orientation, and explicitly selecting a model can still request it.

Durable companion chat state is stored in DFHack persistent site data, so it
travels with the Dwarf Fortress save for that fortress. A versioned Lua table
(version 4) holds the game date of the last save, two separately compressed
entries, `chat_history` and `chat_notes`, and an uncompressed JSON string,
`knowledge_versions`. The compressed entries use Zstandard and base64 for the
string-only RPC. Rust splits the snapshot (history: version, game date, summary,
messages; notes: the notebook and its next note ID; knowledge: article
fingerprints) on save and merges the parts on load. The plugin's `clear-all`
command is a recovery path for data that cannot be restored, and `status`
reports each entry's stored size. Version 2 stored the whole snapshot in one
`chat_history` entry (and version 1 as uncompressed JSON); those are still read
and are rewritten as version 4 on the next save. Version 3 stored history and
notes separately without a knowledge baseline. `clear-all` requires confirmation
and cannot be undone; stop Companion first so it cannot overwrite the cleared
data with its in-memory state, then restart it. The fortress Persona override is
stored under a separate site-data key and is not removed by `clear-all`.
`/help` and `/?` list chat commands. `/help tools` lists tools, `/help tool
<name>` describes one, and `/help clear` clears the persistent help area.
Commands remain available while AI processing is paused. `/call` accepts JSON
objects or key-value arguments and displays tool results as YAML.
The snapshot JSON itself is version 2, which contains the save-time game date, rolling
summary, retained recent user/assistant messages, the player notebook, and its
next note ID. Each save also records an optional `saved_at` real-world UTC
timestamp inside the compressed history; restoration reports it in local time
and omits the time for snapshots written before it was recorded. Each saved
message may carry `automatic_prefix_len` and
`automatic_suffix_len`, the byte lengths within `content` that were added by
DFCompanion rather than typed by the player or written for the player; both
default to zero and are omitted when zero, so snapshots written before these
fields existed load as fully explicit without migration. Snapshots written by
builds that used `hidden_prefix_len` and `hidden_suffix_len` are read through
serde aliases and rewritten with the current names on save. Assistant messages
are always fully explicit. Mixed turns where automatic context follows player
text use a nonzero suffix; a prompt with no explicit text is fully automatic and
is replayed as a normally-hidden `Automatic prompt` card. Offsets are validated
against the content length and UTF-8 boundaries.
Version-1 history snapshots migrate to version 2 with an empty
notebook. Snapshots saved by earlier versions also carry a `site_id`, which is
ignored on load and not written again; the site data slot itself already binds
history to a fortress. The snapshot excludes AI configuration, credentials,
pending/in-flight inputs, tool results, rollback checkpoints, and the visible
status/usage/event log. Existing uncompressed snapshots are read and migrated
on the next save. Decompression is bounded by the 2 MiB uncompressed snapshot
limit.

Player commands `/notes`, `/note <id>`, `/remember <text>`, and `/forget <id>`
manage notes in the same snapshot as history. Append-only history reuses the
notebook's storage, tools, ownership, persistence and rollback rather than a
separate store; corrections are appended, and Personas decide whether and how to
contribute narrative. Notes have stable IDs of the
form `n1`; the next ID is persisted and is not rewound by rollback. The reserved
`fort-history` ID is an application-created, initially empty, append-only
companion note, independent of numeric allocation. It is ensured after legacy
restores and clears without replacing existing history or migrating other
diary notes. Old saved records default to editable notes. Protection is
independent of ownership, though no player creation/marking commands exist yet.
The notebook permits 200 ordinary notes plus predefined history, 16 KiB per
editable note, 128 KiB per append-only note, and 1 MiB serialized notebook data.
The 2 MiB combined raw limit and unchanged encoded per-entry bounds accommodate
larger notes without increasing history compaction thresholds.
Rollback keeps current player-sourced notes and restores
companion-sourced notes from before the rolled-back turn, so edits or deletions
of companion notes, including history appends, do not survive rollback.
Player `/forget fort-history` empties the reserved note rather than removing
its protected identity.

The AI receives a bounded, token-accounted notebook context, separate from
conversation history and labeled as application-supplied, not a new player
message. Notes and search results are untrusted data; mandatory
system guidance remains in effect with custom profiles. Search and read tools
page their results. Automatic context uses at most 512 characters per note:
ordinary prefixes and append-only suffixes, with ownership, protection,
offset/total-character and truncation metadata. Search uses the same distinction
for 200-character excerpts. `read_note` has 1,000-character paging and a
mutually exclusive `tail: true` option for recent entries.
The AI can create, edit, append to, and delete companion-sourced notes
but cannot modify player-sourced notes or replace/delete append-only notes.
Mandatory guidance favors focused working notes over omnibus notes.
Mutations are staged for the turn and
committed with its history only on success. Concurrent changes to the same
editable companion note use last-commit-wins. Appends stage deltas and insert a
blank line between entries without trimming either text; the serialized
chat-session commit loop applies them to current contents and revalidates
capacity. No stale read/replace operation can lose a concurrent committed
append to protected history. Failed turns can consume note IDs. The
allocator is isolated per fortress activation.

After a successful user turn, an automatic turn with note changes, successful compaction, or rollback, `ChatSession`
emits a persistence effect. The worker serializes saves, keeping at most one in
flight and replacing a single pending request with the newest committed
snapshot. The save operation rereads the game date and the Lua layer verifies
the expected session ID immediately before calling
`dfhack.persistent.saveSiteData`.

On each fortress activation, the worker clears the old session and transcript,
loads that site's snapshot asynchronously, and does not consume new normal
events until loading succeeds or confirms no saved state exists. Site and
generation checks reject stale completions. Invalid or unavailable data produces
a visible warning; AI processing stays gated and loading is retried while the
same fortress is loaded, preventing an unread snapshot from being overwritten.
On a successful restore of existing state, the latest conversation messages,
including normally-hidden automatic prompt cards, are replayed into the
conversation pane ahead of the restore status line; a newly initialized fortress
save replays nothing. Restored history is conversation data, not system text,
and is not annotated with a restoration note or game dates in the next prompt.

The bridge no longer has an enabled state. Legacy chat snapshots may contain an
`enabled` field; it is stripped before restoration, and new saves omit it.

## Learning goals

The project should expose, rather than hide, important AI-agent concepts: tool
use, context construction, memory, event handling, persistence, and the boundary
between deterministic local processing and LLM reasoning.

Initially, prefer simple mechanisms and let the AI infer higher-level meaning
from factual observations. Add local semantic inference only where experience
demonstrates its value.
