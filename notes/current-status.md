# Current Status

## Native window (Wry/WinIT) — Stage 4 validation

A native window is now implemented and working. Key items to verify manually:

- Window open/close initiates graceful shutdown of the full DFC process.
- Minimize/restore works without shutdown.
- WebView2 missing-runtime dialog appears with the download URL when WebView2
  is not installed (requires testing on a system without WebView2, or temporarily
  renaming the runtime DLL).
- `--no-window` flag correctly starts in headless browser mode.
- Existing HTMX, chat, settings, clipboard, keyboard, and resize behavior works
  inside the embedded window.
- Confirm the VS Code debug configurations (`Debug DFCompanion`) work correctly
  now that the default build opens a native window.

### Architecture notes

- `Cargo.toml` is a workspace root with `crates/dfcompanion-window` as a library
  member. The window crate contains all Wry/WinIT code.
- `main()` runs in three phases: async backend startup (HTTP bind + worker spawn)
  via `rt.block_on`, synchronous `run_window` on the main thread (required by
  winit), then async shutdown via another `rt.block_on`.
- `WebView2Loader.dll` is bundled next to the exe by `build.rs` (from
  `bin/x64/`), allowing the process to reach `main()` on GNU Windows builds even
  if the WebView2 runtime is not installed.
- WebView2 runtime failures surface as a native `MessageBoxW` dialog with the
  official download URL, then a non-zero exit.
- The window dependency is unconditional on Windows. The `--no-window` flag
  skips window creation at runtime (useful for development and the VS Code
  debugger workflow).

## Current Focus

- Playtest the sortable game time format with a live game. Reload the Lua
  modules (or restart DF/DFHack) so `common.format_date` emits
  `YYYYY-MM-DDFHH:MM:SS`, then confirm that forwarded events,
  `get_fortress_overview`'s `game_date`, the dead-and-missing `died` field and
  report `from`/`to` filters all round-trip through it. Check that the AI renders
  dates with the `format_game_time` tool instead of quoting the raw sortable
  string, and that those calls stay exempt from the per-turn tool budget. Chat
  state saved in the legacy `YYYY-MM-DD:ticks` form must still load unchanged.
- Playtest prompt game-state indicators in live play: verify ticks since the
  last prompt (including restored saves), unprocessed urgent/mundane
  announcement flags, pause state, and the appended startup-orientation
  statement. Install the updated Lua reports module before testing the
  mundane-announcement flag.
- Playtest candidate searches with exact skill keys and labor-coverage evidence.
  Verify that the AI distinguishes enabled labor and recorded skills from
  actual replacement availability or appointment eligibility. Install/reload
  the Lua modules and restart the service before live testing.
- Playtest `list_deities` discovery and filtered worshipper rosters with the AI.
  Rebuild/restart DFCompanion for the updated tool guidance; verify that it
  retains multiple deity relationships rather than assuming exclusive worship.
- Playtest deferred-signal replay after reconnection. Review starvation and
  memory growth under sustained priority traffic before changing lifecycle/control
  fairness. Consider whether individual `ChatEffect` uses can be simplified.
- Finish and playtest the passive polling migration. Verify urgent catch-up,
  queue saturation, retention gaps, and session changes. Test polled check-ins across pause,
  save/load, outages, failed acknowledgments and overlapping AI turns.
- Playtest full-output-allowance compaction and its single shared recovery for
  output exhaustion or oversized summaries. Compare first-attempt versus
  recovered success, summary coherence/compression and latency across models;
  the usefulness of requesting no reasoning on recovery remains unproven.
  Verify that terminal failures preserve history and pending reports/player
  messages. Rebuild/restart to activate these changes; do not reset history
  merely to resume evaluation.
- Playtest compact-first work-order, stockpile and zone retrieval. Check that
  summaries suffice for ordinary questions and that the Companion requests
  full detail before explaining conditions, acceptance filters or routing
  targets. Compare provider rounds, tool-result tokens, omissions and response
  time; enrich summaries if unnecessary drill-down offsets the payload savings.
- Exercise notification retention eviction in the development MCP eavesdrop
  tools. Compare final escaped response sizes and selected evidence pages in
  live use. Use `--capture-tool-evidence` at launch when tool payload excerpts
  are wanted; earlier interactions cannot be recovered. Keep recent-chat
  analysis inside MCP tool calls, without temporary-file projections or ad hoc
  terminal summarization.
- Collect Companion telemetry in live play before tightening limits. Review
  per-request estimate error, long-latency tails, tool-result contributions,
  guard hits, first-attempt versus recovered success, and compaction size/cache
  effects by model/profile and source fingerprint. Check file rotation and
  telemetry warnings during longer sessions. Debug builds intentionally use
  looser development limits.
  Use the [local analyzer](../tools/analyze-telemetry.ps1) on supplied captures.
  The latest live capture showed consistent orientation, player and report
  source labels; validate periodic-check labels and known cancellation/tool-
  failure categories in future live captures, including pause/resume and
  fortress changes. Keep legacy orientation and missing cache observations
  explicitly unknown.
  At each review of supplied or explicitly inspected local captures, tell the
  player when the evidence supports a change, explain the recommendation, and
  distinguish actionable findings from questions needing more data. Do not
  wait for an arbitrary session count. This is a review responsibility, not
  unattended monitoring between development conversations.
  A small low-reasoning OpenRouter DeepSeek sample showed stronger investigative
  tool use but long multi-round player turns; the slowest took 85 seconds, with
  12 provider requests and 36 tool calls. Investigate grouped material queries
  and unnecessary round trips without assuming all those calls were redundant.
- Exercise bounded finalization, visible-text output exhaustion and transient
  retries with live providers. Verify that final answers acknowledge incomplete
  investigation and that unrecoverable failures keep pending player context.
  Add deterministic synthetic/captured-tool replay and quality rubrics later;
  full preserved-fortress fixtures are not a prerequisite for initial tuning.
- Check the revised automatic-turn silence instruction in live play, especially
  with Haiku: `NO_COMMENT` should appear alone and should not accompany a
  substantive answer. Also check that potentially important concerns lead to
  appropriate tool use, stale companion notes are maintained, repeated
  unsupported warnings decrease, and application-supplied notes are not
  attributed to a fresh player message. An earlier capture had no tool calls
  in 81 game-report turns; a later live snapshot showed tool use and note edits
  during report turns, but still contained unsupported conclusions and repeated
  low-value commentary. Prompt changes are not proof of improvement.
- Check whether knowledge article updates prompt appropriate note corrections.
  Review and refine the sourced articles,
  especially how recipe fuel appears in actual tool output and the causes of
  missing death announcements; check attribution and licensing before bundling
  additional material.
- During ongoing playtesting, verify per-fortress knowledge-update awareness
  across fortress switches, game rollback, and failed or cancelled update turns.
  For persistence testing, save & unload, then reload the intended world,
  timeline, and fortress.
  Before testing Lua persistence changes, restart DF/DFHack to load the updated
  modules and verify the baseline in the intended save before editing articles.
- `get_fortress_overview` no longer reports `save_name`: it caused the AI to
  misread an unrelated-to-gameplay change (for example a new timeline or
  autosave rotation) as significant, and it offered no value a Companion AI
  needs. `world_name` remains as the stable identifier. A KB article was not
  the right fix for a field already in the model's context on every overview call.
  Confirm in live play that the removal resolves the original confusion.
- Verify fortress Persona override persistence across a save/reload and
  deleted-reference recovery with a live fortress. Verify the custom
  model-list override with a live provider when convenient. Legacy
  configuration conversion is implemented for existing profile system text;
  broader compatibility is not a priority.
- A future foreign MCP client bypasses `rpc.dfcompanion` and will need its own
  fortress session check.
- Review trace output for save overhead. Verify automatic retry after an initial
  restore failure during
  a fortress transition, including an unload while a restore is in flight.
  Verify fortress readiness reporting during save. Investigate duplicate
  fortress-loaded notices if they recur.
- Exercise geometry questions with one or more AI providers. Refine the compact
  representation only if live responses show ambiguity in directions, levels,
  or place relationships.
- Verify the DFCompanion outage popup interactively with the service stopped.
  A `dfhack-run`-initiated probe exposed a popup that could not be dismissed
  and required terminating the game; confirm it can be dismissed and the game
  can be unpaused, disabled, or saved normally before treating this behavior as
  safe.