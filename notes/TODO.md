# Improvements wishlist

Items that are still speculative are prefixed with a question mark.

## Architecture changes

These items are either in support of other wish list items or are aimed at
improving maintainability or comprehension of the code. As other items get
accepted and thought through, they may get broken down into items here to
prepare underlying infrastructure.

- ? Move global DFCompanion configuration to DFHack's `dfhack-config` using
  `dfhack.filesystem`. Consider migration, startup and editing without a
  running game, multiple DF installations, portability, and failure handling.
  Keep API keys in the operating system credential vault, not DFHack data.
- Continue investigating "AI history compaction failed" events. One oversized
  context left chat unusable for the fortress until its history was deleted;
  a 2026-12-06 DeepSeek capture reproduced a different output-side failure:
  the initial 2,560-token allowance was consumed by reasoning, then recovery
  completed with a 6,076-estimated-token summary above the 5,120-token ceiling.
  Evaluate the revised full-allowance compaction and bounded size recovery in
  live play using telemetry's size, budget and recovery records without
  logging conversation content. Compare summary coherence, compression,
  latency and failure rates across models before changing acceptance limits.
  - Evaluate whether the retained no-reasoning second attempt is useful once
    the first attempt has the full allowance. Earlier Haiku retries succeeded
    with reasoning already off; a DeepSeek retry succeeded after both changing
    reasoning and raising the allowance, so reduced reasoning's benefit has
    not been isolated. Consider a separate compaction profile if supported by
    comparative evidence.
  - Improve recovery UX for failures that remain after the bounded retry,
    preserving history and pending user context without requiring deletion.
- ? Refactor AI tools as an MCP service.
- ? Provide a static reference fortress for live tests, so assertions about
  specific fortress content (for example named stockpiles) can be strict
  instead of being skipped when the loaded fortress lacks that content.
- Make `tools/Reload-DFCompanion.ps1` reliable for reloading updated Lua scripts
  in a running DFHack instance. It clears `package.loaded` entries, but the
  modules are loaded with `reqscript` and cached in `dfhack.internal.scripts`, so
  they may never be refreshed. The reload snippet in
  `.github/instructions/lua-testing.instructions.md`, which clears the script
  cache while preserving `lifecycle`, is a starting point.
- ? Aggressively share prompt strings across `Prompt`, chat history messages,
  and display notifications (for example with `Arc<str>`) so automatic and
  explicit text is not duplicated in memory. This likely requires `Prompt` to
  store its automatic and explicit parts separately rather than as one assembled
  string plus lengths. Evaluate whether the allocation savings justify the
  added ownership complexity.
- Decide whether to remove the Lua functions `set_checkin_interval` and
  `set_checkin_event_turns` from `rpc.dfcompanion`. DFCompanion no longer calls
  them; only `tests/lua/polling_settings.lua` uses the first. Fortress settings
  are saved with `save_settings`.

## AI interaction

Items that are primarily about the mechanics of AI interactions.
- Review live Companion telemetry distributions and quality before tightening
  development limits. Use the [analysis workflow](../tools/analyze-telemetry.ps1)
  for estimator error, per-tool contribution, compaction savings/cache effects
  and automatic-turn yield;
  include failed, cancelled and guard-limited attempts rather than treating
  current ceilings as the full distribution.
  - Investigate model- and adapter-dependent input-estimation error and
    compaction headroom. Haiku via OpenAI Responses reported roughly 41–50%
    more initial input tokens than estimated, causing even small roster results
    to be omitted at the 32,768-token context setting. Compare protocols
    separately before attributing the difference to the model.
- Tune categorization of announcements.
  - Current categories are 'urgent' and 'mundane'.
  - Possibly add separate tools for battle reports.
  - See https://dwarffortresswiki.org/index.php/Announcements.txt
  - Possibly flag "urgent" announcements based on presence of "interruptive flags":
    - ``local f = df.global.d_init.announcements.flags[r.type]; if f.pause or f.recenter or f.box or f.alert then ...``
- Add deterministic synthetic/captured-tool replay with a small memory/correction
  rubric. Missing replay coverage is not a model failure; preserved fortress
  saves can supplement rather than block this work.
- Add dynamic Companion model selection for game-report processing, possibly as
  per-job choices (chat, automatic turns, compaction) with friendly tiers.
- Evaluate the `agentai` crate only as a narrow proof of concept; it must
  preserve pending context, queue behavior, tool limits, compaction and rollback.
- Compare Companion models before substantial limit tuning, retaining DeepSeek
  as a baseline and evaluating free-model suitability for onboarding. See the
  [trial matrix and evaluation criteria](./model-evaluation.md).
  A small OpenRouter `deepseek/deepseek-v4.1-flash` low-reasoning sample had
  four player turns; the slowest took 85 seconds across 12 provider requests
  and 36 tool calls, including 17 `search_items` and 9 `get_reaction` calls.
  The provider reported 14,377 reasoning tokens across that turn. Investigate
  whether more targeted or grouped queries can reduce round trips without
  sacrificing answer quality; call counts alone do not prove redundancy.
- Support for other media types in chat, both outgoing and incoming.
- Add player chat commands to create append-only notes or mark existing notes
  append-only; currently only the predefined `fort-history` is created in this
  mode. See the notebook design in [architecture.md](./architecture.md).
- Review note structure and maintenance to reduce stale or contradictory memory.
  Discourage omnibus notes in AI instructions; prefer focused topics so a
  correction can update the relevant note without rewriting unrelated facts.
  - Consider distinct timestamped observations (mandatory observation game
    date/source), long-lived directives, and medium-longevity goals. Define
    freshness and completion expectations before choosing metadata or tools;
    an edit timestamp is not necessarily an observation timestamp.
  - Consider explicit supersession/retirement, retaining old notes for
    historical searches while excluding them from ordinary automatic context.
    Partial corrections to an omnibus note must not retire unrelated content.
  - Consider revision-checked targeted patches to make small corrections cheap
    and safe, rather than creating competing notes or replacing entire notes.
  - A 2026-12-04/05 capture created provisional armor-sizing note `n11`, then
    confirmed note `n12` without resolving the earlier note. Teach and replay
    the focused-topic lifecycle: find an existing editable note, read its
    complete relevant contents, then update or explicitly supersede it when
    evidence changes. Never replace a whole note using a search/context
    excerpt. Separate current conclusions from dated append-only history;
    fixing omnibus notes alone does not prevent competing focused notes.
  - Keep append-only history distinct from authoritative current-state memory.
    These are design ideas, not a plan for automatic free-text contradiction
    detection; compare them against simpler focused-note guidance first.
- Support for Ollama (local model execution)
- ? Support for intermediate "reasoning" output.
- Investigate the use of foreign Dwarf Fortress MCP services such as
  `dfhack-mcp`, with DFCompanion as an MCP client.
  - Keep it optional and off by default (it needs Node.js), pin its version, and
    expose only an allowlist of read-only tools that respect player knowledge.
  - Keep DFCompanion's own lifecycle check authoritative. A foreign service
    bypasses `rpc.dfcompanion`, so it needs its own fortress session check.
  - `ai_tools` dispatch is synchronous; external tools need a separate async path.
- Measure the hybrid `tool_help` design in play. Short descriptions and full
  schemas are sent in every request; detailed semantics remain available
  on demand. Compare tool-call retries, help invocations, provider rounds, and
  prompt tokens to decide whether additional pruning is worthwhile.
- Tighten game-domain reasoning guidance: verify recipes and workshop
  requirements with live tools when available; when evidence is missing, state
  uncertainty rather than repeatedly speculating from remembered game
  mechanics. Prefer a concise answer over extended unresolved deliberation.
  - Evaluate how models handle missing evidence and player corrections. Haiku
    concluded a resident was not a necromancer from a profession field that
    cannot establish that, then treated stress 2,340 (category `fine`) as high.
    It also treated earlier tool-budget failures as a current inability after
    compaction, without retrying. Make tool-output caveats and stress categories
    clear, and test that the AI respects them without adding unnecessary bulk.
  - Review and expand the initial fortress-independent knowledge articles,
    including zones versus locations, recipe fuel at magma versus non-magma
    workshops, death announcements, and artifact rumors and visitor intrigue.
    Avoid treating visitor status or a rumor as proof of innocence or a plot.
  - ? Consider version tracking for tools and their documentation similar to
    that used for KB articles.
  - Lexical search now tokenizes title/id/keywords/body into word sets,
    stems with the `snowstem` crate (English Snowball), and scores an
    optional per-article `keywords` field like the title. A fixed
    `(query, expected article id)` eval set in
    `src/knowledge/tests.rs` (`RETRIEVAL_CASES`) guards this; extend it
    with real player phrasing found in play before considering embeddings
    or a vector database.
    - Evaluate direct-topic relevance and explicit no-answer signals. Cavern
      grazing and armor-sizing searches returned farming/justice and other
      broadly matching articles, prompting repeated searches without reading
      an article. Include queries such as "how do minecart rollers work",
      where generic terms surface unrelated articles. Consider matched-term
      evidence or concise snippets and a tested relevance threshold;
      distinguish a title-list hit from verified article guidance. The new
      mechanics retrieval cases cover these topics, but top-five inclusion
      alone does not measure irrelevant-result noise.
  - Put critical tool-output caveats close to the relevant tool, so they do not
    depend on the model realizing it should search for them. For example, death
    announcements may be absent because deaths were not witnessed or because
    of game bugs; reports are not a complete record of deaths. Revisit other
    tool fields opportunistically as similar misreadings turn up in play,
    rather than auditing every field up front. `get_fortress_overview`'s
    `save_name` field is one instance where the better fix was removing the
    field: it changes on an unrelated-to-gameplay event (a new timeline,
    folder, or autosave rotation) and gave the Companion AI nothing useful,
    so it no longer appears in the tool's output. Prefer removal over a
    caveat whenever a field offers the AI no real value, since a smaller
    tool result is rare and worth taking.
- Consider provider-specific reasoning controls beyond the implemented
  per-model `default`, `off`, `low`, `medium`, and `high` modes: `minimal`,
  `xhigh`, `max`, and numeric budgets. Use model-discovery capability metadata
  if available before exposing unsupported options.

## Game-state tool improvements

These follow-ups came from reviewing saved companion transcripts and would
reduce the number of tool calls and inferences needed to answer common
fortress-management questions.

### P0 — correctness blockers and broad question classes

- Distinguish fortress-owned stock and livestock from merchant/caravan goods
  in searches, counts and supply summaries. A 2026-12-04/05 exchange counted
  merchant turkeys as the player's flock and later retracted supposedly
  laid eggs when they departed with the caravan. Add explicit provenance and
  availability filters, including container contents. Personal pet ownership,
  tameness and depot coordinates are not equivalent to fortress ownership:
  unowned fort animals exist, and player-owned trade goods can be at the depot.
  Test merchant goods, purchased goods, player goods delivered for trade, and
  mixed/container-held stock. Apply the distinction to aggregates as well as
  individual queries, and keep unknown ownership/availability explicit.
- Investigate player-visible special identities beyond DFHack's readable-name
  descriptions in resident/unit details. Profession names and missing
  descriptions cannot rule out such identities; strange moods are unrelated.
  Verify visibility before exposing additional fields, and distinguish unknown
  or unavailable information from a confirmed absence.
- Add an item-instance query and optional fortress-wide inclusion of carried
  items. Results should identify holder/container, exact position, material,
  quality, wear, forbidden/reserved state and, where relevant, squad
  assignment. Include queryable emotional attachment and ownership
  relationships, or expose attachments in unit details, because replacement
  of carried equipment can otherwise cause unexpected happiness loss.
  For armor/clothing, include sizing metadata and expose selected target-race
  overrides in production readouts where available, separately from the
  maker's default size. Explicit size selection is an alternative to
  excluding human crafters; see [equipment-fit guidance](../kb/articles/armor-clothing-sizing-and-production.md).
- Improve report/event fidelity: preserve unknown types instead of mapping them
  to unrelated categories, add structured departure events for fortress
  members, and support unit/position-based report queries without relying only
  on announcement text.
- Connect squad equipment gaps to available item stock, and include squad
  position/rank in unit work details so uniform and unit-centric questions do
  not require parallel list/detail calls.

### P1 — high-value joins and compact diagnostics

- Assess whether candidate shortlists need additional compact assignment or
  replacement-availability evidence beyond native labor toggles and recorded
  skills. Do not infer job/role eligibility or essentiality from those counts;
  validate any future ranking or filtering against observable game evidence.
- Add a player-visible entity readout for guilds and religions, including names,
  types, member counts, worshipped deities, and associated locations where
  known. This would join unit affiliations to the correct halls and avoid
  claiming an entity has no members based only on a sample of residents.
- Add burrow inspection, including names, active state, bounds, and assigned
  residents. The live transcript identified an active "Indoors" burrow as the
  cause of animal-handling and hauling access failures that had looked like
  pathing problems; report assignments as evidence without claiming they prove
  reachability.
- Extend numeric work-order condition evaluation beyond simple visible-stock
  comparisons. Verify the game's manager-count rules for ownership, item
  availability, containers and stack sizes before treating observations as
  authoritative; support additional filters only when their semantics are
  known. Improve input/output classification without guessing about ambiguous
  or overlapping matches. Keep unsupported conditions unevaluated and do not
  infer activation from observed counts or the stored `is_active` flag.
- Ensure tool results consistently pair machine-only IDs with player-visible
  names and locations, so the mandatory system guidance can present natural
  labels without losing useful cross-reference information.
- Add per-order production progress, such as completed count and last
  completion date when available. Distinguish progress derived from
  `amount_total - amount_left` from observed stock, which can differ due to
  consumption, containers, or incomplete item visibility.
- Clarify workshop `job_count` as queued jobs only and expose relevant pending
  manager-order demand when available. A workshop with no instantiated job can
  still be affected by a manager order; do not present zero queued jobs as
  proof that no production is pending.
- Add construction/building-state inspection for in-progress or failed
  construction: building id/type, target coordinates, required furnishing,
  known missing/blocked resources, assigned job, and reported failure reason.
  - In the 2026-12-04/05 chat, furniture-construction cancellations were
    attributed to nearby gems/boulders without a demonstrated blocker.
    Replays should require reported job/tile evidence before naming a cause
    or recommending forbidding, dumping or digging; an item snapshot alone
    does not establish why a job was cancelled. Also distinguish stored
    furnishings from installed buildings.
- Include specialized/hauling conflicts in the labor output. For example, flag
  an unspecialized member of a production detail while an everybody-mode Haulers
  detail is active.
- Extend labor coverage with skill-level filters and determine which trades
  would become uncovered if a particular unit changed roles.
- Make material and reaction classes searchable. `search_items` and
  `list_work_orders` should share vocabulary for concepts such as flux, and a
  zero-result search should distinguish no matches from an unknown
  skill/material term. Evaluate grouped material queries for questions that
  otherwise require separate searches for multiple ores or flux stones.
- Add a stockpile-contents query that includes items inside bins and
  containers, rather than only container objects or top-level contents. Report
  coverage/truncation clearly; container contents obscured a discrepancy
  between work-order progress and item-search counts in live use.
- Add hive inspection for player-visible settings and status: location,
  colony presence, install/gather options, outdoor access, split readiness,
  and honeycomb/royal jelly contents. Where DFHack exposes reliable data,
  report when a colony was last installed or split and when products were
  last harvested, or the relevant elapsed time. A live probe found hive flags
  and fields named `age`, `split_timer`, `activity_timer`, `install_timer`,
  and `gather_timer`; verify their semantics and whether they preserve event
  dates before using them. Leave unavailable history unknown, and do not
  infer a production problem from absent honey without timing evidence. See
  [beekeeping guidance](../kb/articles/beekeeping-and-wild-colonies.md).
- Add stockpile link filters to identify unlinked piles and inspect particular
  workshop/pile routing relationships. Treat give and take as distinct,
  intentional directions rather than labeling one-way links contradictory.
- Distinguish natural floor, constructed floor, and objective sky exposure in
  floor plans; include sky exposure for creatures when available. Avoid
  treating "inside the fortress" as an objective state for disconnected sites.
- Extend `inspect_tile` with additional construction/object details not covered
  by the first implementation.
- Allow creature lists to be filtered by z/area/zone, disposition, and, where
  supported, sky-exposed status. Consider a convenience "above ground / surface
  exposure" query. This is especially useful for locating residents, livestock,
  or hostile creatures near an entrance.
- Expose player-visible pen/pasture assignments, not just assigned counts or
  current creature positions. A live session could not verify which animals
  belonged to a grazing pen, and proximity was incorrectly treated as proof
  of assignment. Keep assigned membership separate from current location.
  Include usable forage/floor evidence where available; do not count a
  separate poultry pen as grazing capacity or infer a starvation deadline
  from total zone area and animal count alone. See
  [grazing and enclosure guidance](../kb/articles/underground-grazing-and-pasture-safety.md).
- Investigate reports where `inspect_tile` returns no creatures at a tile
  matching a creature's reported position. Clarify current versus last-observed
  position and visibility limits so callers do not treat an empty tile result
  as proof that the creature is absent.
- ? Add a bounded pathability/reachability query, for example between two
  visible coordinates or from a tile to a named zone. The result should explain
  blockers such as locked/forbidden passages without exposing hidden tiles.
- Extend candidate search with multiple skill and attribute constraints in one
  call, plus useful filters such as idle/currently working and inline physical
  attributes for ranked results. Consider squad include/exclude, profession
  filters, age range, exclude-unit IDs, maximum attributes and wounded-only.
- Add a squad-readiness view that exposes the squad uniform template,
  schedule/alert/standing orders, station and barrack/burrow assignment, and
  enough automation attribution to distinguish a combat squad from a rotating
  training squad.
- ? Add state-change and trend snapshots for repeated observations, with compact
  deltas for stock, population, workshop throughput, roster membership and
  notable status changes, including per-order progress where dates are
  available. For creatures, label a disappearance strictly as
  "no longer observed" rather than asserting that a unit left, died, or changed
  map. Dwarf Fortress may intentionally withhold that distinction for
  fog-of-war reasons, so a presence diff is useful observational context but
  not definitive state.
- Add a recent-arrivals/change-since view for creatures. Prefer an explicit
  arrival or observation date and a last-seen baseline over inference from
  monotonically increasing unit IDs or conversation memory, while preserving
  the "not currently visible" ambiguity.
- Expose player-visible created/imported/exported wealth and relevant
  population-cap settings for migration questions. Include caravan departure
  and last-reported wealth evidence where actually available; label a current
  total separately from historical reporting, and leave unavailable values
  unknown. The 2026-12-04/05 conversation alternated between unhappiness and
  wealth explanations without sufficient evidence. Nearby civilization sites,
  resident counts, or wealth alone cannot establish the cause of a missing
  wave. See [migration guidance](../kb/articles/immigration-and-missing-migrant-waves.md).
- Add a justice/mandates readout for active export bans and similar orders:
  affected goods, issuing official, active/expired state, and mandate details
  available to the player.

### P2 — deeper domain summaries and speculation

- Add first-class location-role data: temple deity and religion, available or
  vacant location positions and eligibility-relevant fields. Guildhall
  organization mapping is tracked in P1.
- Consider targeted fortress-logistics summaries for hospital readiness
  (beds/supplies/qualified staff), farm plots and seed/crop production, and
  caravan/depot state. These should aggregate actionable facts rather than
  expose another raw list.
- ? Add opt-in historical records for deaths (cause/circumstances), notable
  relationships or mandates, and fortress-owned artifacts without broadly
  exposing hidden legends data. Keep these constrained by the same
  player-knowledge boundary as the live game tools.

## UI improvements

- Guided first-run setup: choose a provider, get and paste a key, test the
  connection with a tiny real request, and pick a model.
- Translate provider and network failures into plain-language explanations.
- Export and import model profiles and Personas without API keys.
- Add a Notes field to model profiles, for the player's own remarks (as
  providers already have). It is never sent to the AI.
- Speculative: keep statistics per model profile on the costs the provider
  actually reports, and compare them with the estimates from the configured
  prices. The idea came from OpenRouter, where a model has no single quotable
  price because the serving provider is not known until each interaction. This
  means keeping quite a bit of data over time, so settle what is stored, for how
  long and whether it is worth it first.
  - Gateways such as OpenRouter often report the cost, though `genai` does not
    surface it in its Rust types. It may be recoverable from
    `ChatResponse::captured_raw_body`, which (in `genai` 0.7.6) needs the
    `capture_raw_body` chat option and is filled for non-streaming requests only.
    Keep just the cost figure: the raw body also holds the reply text.
- Show context use toward compaction, and what the next turn will send.
- Elide repetitive headers in Conversation transcript.
  - Especially for game events, but possibly others as well.
- Token count limit editing
  - If possible, retrieve value. (No standard for this.)
  - Translate to/from suffixed numbers
    - SI: k = 1,000, M = 1,000,000
    - IEC: Ki = 2^10, Mi = 2^20
- Investigate replacing the modal spending-limit dialog with a pause plus an
  announcement instead of the dialog. The modal dialog may be what makes
  interaction with the DFCompanion plugin seize up: while it is open, the rest
  of the page is inert. Consider:
  what exactly the announcement is (an in-game DFHack announcement vs. a
  conversation Status message), how the player still renews the budget and
  resumes processing (announcement wording, a DFHack command or keybinding, or
  referring to the companion), how the optional game-pause side effect interacts
  with the new flow, read-only instances, and dismissal semantics so a renewed
  budget does not silently resume.
- Explore holding API key changes (new, replaced and deleted keys) as drafts that
  Apply saves and Revert page discards, like the rest of Settings, instead of
  saving each one immediately. Consider: how long a typed key stays in page
  memory, how a staged deletion is shown and undone, and what happens when the
  credential vault refuses one key after others have been saved.
- Give the provider rows on the API keys page the same padding as the rows on the
  other Settings pages (UI plan Phase 5).

## Documentation

- Add screenshots to `README.md` and `docs/user-guide.md`.
- Replace the `TODO-RELEASES-URL` placeholder in both once releases exist.
- Walk through the user guide on a clean machine, with a new and an existing
  fortress.
- Add a Help link in the app that opens the user guide in the browser.
- Early 2027: recheck Google's Gemini API terms. If they have changed
  significantly, reconsider the disabled preset and the user guide's note.

## Deployment

- ? Automated builds on GitHub.
- Build a method of release and distribution for 0.1.0.
  - A release is the bare MSVC-built executable, with no archive. It embeds the
    DFHack scripts and installs them itself (see
    [architecture.md](./architecture.md)).
  - Link the C runtime statically (`-C target-feature=+crt-static` for
    `x86_64-pc-windows-msvc` in `.cargo/config.toml`), so that
    `VCRUNTIME140.dll` is not needed.
  - Versions: `Cargo.toml` sets the release version and tags are `vX.Y.Z`. The
    mod has its own version in `lua/info.txt`, independent of the executable's.
  - Add a release script that fails if:
    - any file installed into the mod folder changed since the previous release
      tag without `NUMERIC_VERSION` increasing and `DISPLAYED_VERSION` changing
      (the test that hard-codes these values needs loosening);
    - the third-party notices are out of date; or
    - the executable imports a DLL that players might not have.
  - Tell users that Windows will probably warn about an unrecognized app; do not
    hold 0.1.0 for code signing.
  - Keep the console window for 0.1.0.
  - ? Steam Workshop integration.
  - ? Via winget -- easy to explain, should work on all current Windows systems.
  - Figure out an affordable method of providing a trusted image/installation.
    - Look up discussion of this topic by Steve Gibson on Security Now!.
- Design procedure and/or tools to help with DFHack (and DF) updates.
- ? Reword the install-check pause notices to say that automatic AI turns are
  paused, rather than all AI processing, if that is more accurate.

## Verification

Behavior that has not been confirmed in live use.

- When compaction, output limits or provider retries fail for good, chat history
  and pending reports and player messages are kept.
- A fortress Persona override survives save/reload, and recovers when the
  referenced Persona has been deleted.
