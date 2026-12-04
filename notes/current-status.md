# Current Status

## Current Focus

- Collect Companion telemetry in live play before tightening limits. Review
  per-request estimate error, long-latency tails, tool-result contributions,
  guard hits, first-attempt versus recovered success, and compaction size/cache
  effects by model/profile and source fingerprint. Check file rotation and
  telemetry warnings during longer sessions. Debug builds intentionally use
  looser development limits; KR jobs remain outside Companion telemetry.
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
- Exercise knowledge search, companion drafting, and Knowledge Researcher
  jobs in live play. Verify external editing and reload, concurrent jobs, and
  VS Code notification links. Review and refine the initial sourced articles,
  especially how recipe fuel appears in actual tool output and the causes of
  missing death announcements; check attribution and licensing before bundling
  additional material.
- Verify `/research-problem` end to end with a live provider: problems that
  should yield description and output `tool_suggestion`s, one that should
  yield a `kb_article`, one that should yield both, and one where research
  correctly finds nothing to change. Confirm the companion's tool catalog
  reaches the model as intended
  and `tool_help` calls resolve without unnecessary iterations. No
  tool-suggestion file has been applied to an actual tool yet;
  do that only after reviewing a live-generated suggestion.
- Exercise the KR's DFHack stable-documentation search/read tools with a live
  provider, including a documentation-only article, citation/version handling,
  and continuation reads of long pages.
- `get_fortress_overview` no longer reports `save_name`: it caused the AI to
  misread an unrelated-to-gameplay change (for example a new timeline or
  autosave rotation) as significant, and it offered no value a Companion AI
  needs. `world_name` remains as the stable identifier. The KR trial draft
  this previously prompted is deleted; a KB article was not the right fix
  for a field already in the model's context on every overview call.
  Confirm in live play that the removal resolves the original confusion.
- Verify fortress Persona override persistence across a save/reload and
  deleted-reference recovery with a live fortress. Verify the custom
  model-list override with a live provider when convenient. Legacy
  configuration conversion is implemented for existing profile system text;
  broader compatibility is not a priority.
- Fortress session IDs now guard HTTP plugin interactions, chat persistence,
  and all game query and action RPCs. Revisit lifecycle polling next. A future
  foreign MCP client bypasses `rpc.dfcompanion` and will need its own session
  check.
- Player notes are persisted with chat history in version-2 Zstandard-
  compressed, base64-encoded JSON snapshots in DFHack site data. Version-1
  snapshots migrate with an empty notebook. Live testing confirmed AI note
  context, creation, reading, and editing. Verify save/restore and rollback
  with notes in a live fortress; further rollback testing is deferred. Reading
  a live legacy snapshot and migration with a mocked store are verified.
- Complete live DFHack acceptance testing for chat persistence: finish a user
  turn, save and reload, verify restored context and dates, repeat after a
  rollback, and switch between fortress saves. Review trace output for save
  overhead. Verify automatic retry after an initial restore failure during a
  fortress transition, including an unload while a restore is in flight. Verify
  fortress readiness reporting during save and return to the main menu. Two
  fortress-loaded notices were observed on one load; their cause remains
  unverified.
- Verify normal plugin event delivery after the Windows socket-timeout
  correction. The already-accepted test event was cleared from the pending
  retry slot with the player's approval.
- Exercise geometry questions with one or more AI providers. Refine the compact
  representation only if live responses show ambiguity in directions, levels,
  or place relationships.
- Verify the DFCompanion outage popup interactively with the service stopped.
  A `dfhack-run`-initiated probe exposed a popup that could not be dismissed
  and required terminating the game; confirm it can be dismissed and the game
  can be unpaused, disabled, or saved normally before treating this behavior as
  safe.