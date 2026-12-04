# Dwarf Fortress AI Companion

DFCompanion is an early-stage companion for Dwarf Fortress. It connects DFHack observations and player questions in a local web app, with the goal of helping an AI answer questions about a live fortress while leaving control of the game to the player.

This is an experimental prototype, not yet a packaged release. It can send chat turns using OpenAI Chat Completions, OpenAI Responses, or Anthropic after you configure a named AI configuration. You can use any provider you want that supports one of these
APIs and for which you have an API key.

## Getting started

The current Lua event prototype has been tested with Dwarf Fortress 53.16 and DFHack 53.16-r2 on Windows. You need a local DFHack installation and a DFCompanion build. See [BUILDING.md](./BUILDING.md) for developer setup and instructions to build and install the Lua script.

1. Start DFCompanion. The local web app is at <http://127.0.0.1:3000/>.
2. Copy the `dfcompanion <token>` command shown on the web page.
3. With a fortress loaded in Dwarf Fortress, paste that command into the DFHack console. This enables the script and sends a connection-test event.
4. Open **Manage AI models**, then **Manage provider accounts**. Create an account and save its API key, then create a model profile using that account (see [Getting AI API access](#getting-ai-api-access)).
5. Select the configuration on the main page. Review the selected service's privacy policy and data-use terms before chatting.
6. Ask a question in the web app's Chat box. Reports received since the previous AI answer are sent along with your question.

Unsent chat text is kept in the current browser tab's session storage so it
survives navigation and reloads. It is cleared when the chat box is cleared
after a successful send; it is not saved in DFCompanion or the game save.
Browsers may retain session storage when restoring a closed tab.

DFCompanion and DFHack accept connections from localhost only; there is no shared secret.

## Using the DFHack script

When enabled, `dfcompanion.lua` listens for DFHack `REPORT` events and forwards report text to DFCompanion. Only announcements are forwarded, in the same format as the `get_recent_reports` tool (game date, type, category, text). Forwarding is synchronous. If sending fails, the script retains the undelivered report, stays enabled, pauses the game, and writes the reason to the DFHack log. Fix or restart DFCompanion and unpause; the plugin retries that report and resumes forwarding, or pauses again if the service is still unavailable. Run `disable dfcompanion` to stop forwarding. If AI processing becomes blocked while the game is running, DFCompanion pauses it and the script logs the reason without opening a dialog.

- `disable dfcompanion` stops forwarding reports.
- `enable dfcompanion` re-enables it for the current fortress.
- `dfcompanion status` displays its current in-memory state.

The enabled state is saved per fortress and restored when the script is loaded.
A fortress with no companion site data stays unconfigured until it contacts the
service, then automatically enables forwarding. Failed announcements while
unconfigured are logged and skipped without pausing. Older site data without
an enabled setting defaults to enabled. Each change to enabled or disabled
(including an enabled or disabled state restored on fortress load, or automatic enabling)
posts a status message to the conversation; failures to post it are only logged. The service loads the script when it
polls DFHack; to load it at DFHack startup instead, add `dfcompanion status`
to a `dfhack-config/init/dfhack*.init` file. On fortress unload, an undelivered
report is discarded with a warning rather than forwarded to another fortress.
If the bounded event queue fills, the script retains the report, remains
enabled, pauses the game, and reports the condition.

## AI providers and privacy

Create, rename, select, and delete AI model profiles on the **AI Models** page. Each uses a provider account and has a model ID, total context-window size, and reserved output-token limit. Manage model-independent system instructions on the **Personas** page: choose a global Persona and optionally override it for each fortress. If a fortress refers to a Persona that has since been deleted, AI processing stops with an explicit request to choose a replacement rather than silently switching instructions. Manage account interaction methods (OpenAI Chat Completions, OpenAI Responses, or Anthropic) and API URLs on the **Provider Accounts** page. Built-in presets suggest editable account settings, and the preset choice itself is not saved. A **Custom** choice makes no changes to the fields. The main page selector leads with the model ID and shows its provider route second. Use an HTTPS API base URL and the exact model ID accepted by the selected service. HTTP is allowed only for localhost. Provider, profile, Persona, and global selection metadata is stored in `ai-configurations.json` in per-user local application data; a fortress-specific Persona selection is stored with that fortress in DFHack site data. Older profiles receive backward-compatible token-budget defaults and their system text is migrated into a separate Persona. New installations begin with an empty profile list, and existing credential-vault entries are left untouched.

New and existing profiles can use **Refresh models** to query the configured provider
route and merge discovered IDs with built-in suggestions. Refresh is optional;
manual model entry remains available, and discovery failures do not remove
current suggestions. The refresh uses the profile's saved credential and never
returns it to the browser.

Profiles can share an account, its connection, and its API key. Use **Provider
Accounts** to create and manage accounts, keys, and model profiles, or add
another model using an existing profile. Changes to a connection affect all
its profiles. Deleting a profile retains the account and key; delete the unused
account explicitly to remove both.

Use **Model discovery settings** on an account to configure a full model-list URL
and an OpenAI- or Anthropic-compatible list protocol independently of the chat
route. The setting is shared by the account's profiles. A different origin
requires explicit approval to send the account's key there; redirects are not
followed. URLs cannot contain credentials, query strings, or fragments. Clear
custom discovery on the account page before changing the chat service origin.

Each model profile also has a reasoning-effort setting. **Provider default**
preserves the model's normal behavior; Off, Low, Medium, and High are mapped
through `genai` to the selected adapter. Compaction uses Low when the profile is
set to Provider default.

The provider-neutral [`genai` Rust library](https://github.com/jeremychone/rust-genai) supplies the adapters for the three interaction methods. API keys are stored in the operating system credential vault (Windows Credential Manager on Windows), under the provider account; they are never returned to the browser or written to the configuration file or a game save. Use **Forget API key** to remove a key for every profile sharing the account.

DFCompanion does not make AI calls just because reports arrive. It keeps reports in local memory until you ask a question, then sends the accumulated reports and chat context to the selected provider. Review the linked policy and data-use terms before using AI features. Provider policy pages are maintained by the providers and can change.

Transient provider/network failures receive one automatic retry per turn or
compaction operation. Authentication and invalid-request failures are not retried.
If recovery fails, the app displays the error and keeps your pending chat and
reports in memory. Correct the configuration or key if needed, then use **Retry
failed AI request**. Pending context is not saved when DFCompanion exits.

### Getting AI API access

AI API access is separate from using a provider's consumer chat app or subscription, and API calls may incur charges. Sign up directly with the provider you choose:

- **Anthropic:** create or sign in to an account at [Anthropic Console](https://console.anthropic.com/), review API access and billing, then create an API key in the console.
- **OpenAI:** create or sign in to an account at [OpenAI Platform](https://platform.openai.com/), review API billing and limits, then create an API key in the platform.
Google Gemini is intentionally not offered because its terms do not permit the project's intended use. The separate [`genai-rs`](https://github.com/evansenter/genai-rs) project you may encounter is a Gemini API client, not the provider-neutral `genai` crate used by DFCompanion.

Before using a key, check the provider's current pricing, free-tier limits, billing requirements, and model availability. Set any available spending limits or alerts. Keep the key private and enter it only in DFCompanion's local **API key** field; do not paste it into chat, a game save, source code, or a public issue. DFCompanion stores it in the operating system credential vault and sends it to the chosen provider only in the provider's API authentication header.

### Model suggestions

Model names, availability, prices, and capabilities change frequently. These are starting points from the providers' public catalogs as checked on **October 18, 2026**, not fixed defaults or endorsements. Check current availability and pricing in your account before use; enter the exact model ID accepted by your provider.

| Interaction method | Suggested model ID | Why consider it | Current model information |
|---|---|---|---|
| Anthropic | `claude-sonnet-5-5` | A balanced starting point for speed and capability. | [Models overview](https://platform.claude.com/docs/en/models/overview) |
| OpenAI Chat Completions | `gpt-5.4-mini` | A faster, lower-cost option suitable for trying frequent short turns. | [GPT-5.4 Mini](https://developers.openai.com/api/docs/models/gpt-5.4-mini) |
| OpenAI Responses | `gpt-5.4-mini` | Uses OpenAI's Responses API with native tool-call handling. | [Responses API guide](https://developers.openai.com/api/docs/guides/text) |

Treat these suggestions as perishable: the provider's current catalog and your own results should take precedence.

## Current limitations

- The chat Pause control cancels active Companion requests and retains their
  inputs for retry on Run. It also stops automatic report and periodic turns;
  independent knowledge research is unaffected. Start DFCompanion with
  `--start-paused` to defer the initial orientation request until you resume.
  Changing the fortress Persona or model profile may prevent reuse of cached
  prompt context and increase subsequent request cost.
- AI calls occur for player chat, a retry, and once when a configuration is selected or the service starts. If you tick "Let the companion check in on its own", they also occur within 5 seconds after a game event and every 30 seconds while the game is running; the page beeps when such a comment arrives. This is off by default because it uses your API quota. Automatic calls pause after an AI failure until you send a message or retry.
- Input and reserved output budgets come from the selected model profile. Older
  conversation is compacted into an AI-written summary; inputs that do not fit
  remain queued. Tool results that exceed the remaining input budget are
  explicitly reported as omitted. Exploration limits trigger a tools-disabled
  final answer with a visible incomplete-investigation warning; output
  exhaustion gets one concise-answer retry. A second
  truncated answer is rejected rather than silently treated as complete.
- `REPORT` is the only forwarded gameplay event type so far. The usefulness and coverage of other events have not been evaluated.
- Conversation history and pending reports are held in memory only; they are not restored after restarting the Companion.
- Enablement state is in memory; the Lua script does not persist state to the Dwarf Fortress save.
- This is a development prototype without a user installer or packaged release.

## Developer setup

Build, configure the DFHack install directory, install the Lua script, run tests, and set up VS Code using [BUILDING.md](./BUILDING.md).

### Companion telemetry and development limits

Metadata-only Companion telemetry is enabled by default in the `telemetry`
subdirectory of the application's per-user local-data directory. Use
`--no-telemetry` to disable it. It is independent of `RUST_LOG` and does not
appear in ordinary trace files or conversation tracing.

JSONL records contain schema version, UTC timestamp, process-run ID, application
version and a source-content fingerprint (including uncommitted source changes).
Turn and compaction operations have distinct IDs. Their records repeat the model,
profile ID and effective settings, so retained file fragments remain identifiable.
Records cover context estimates, provider attempts and latency, normalized token
usage (including cache and reasoning counters when available), stop classification,
tool result sizes and errors, omissions, compaction sizes, recovery, cancellation
and commit/rejection outcomes. Missing usage is `null`, not zero. Request estimates
use content/schema estimates initially, then reported usage plus estimated
tool-round additions (estimating retained assistant content when usage is
unavailable). A separate normalized-request-JSON estimate is recorded
for comparison, not enforced as a context ceiling: JSON escaping can inflate it.
Neither estimate is a provider tokenizer or ground truth.
There is no dollar-cost calculation yet.
Reasoning tokens are a breakdown of normalized output usage, not extra tokens
to add to the output total.

The writer uses a non-blocking 1,024-record queue, rotates at 8 MiB and retains up
to eight files across runs (64 MiB total). Console/UI warnings report unavailable
storage or lost records; a `telemetry_loss` record marks incomplete captures when
writing is possible. Accepted records are drained and synced on orderly shutdown.
Crashes and process termination can leave incomplete operations or a partial last
line; do not score these as completed turns. Retention can also remove an operation's
earlier records. Do not treat either kind of capture as complete.

Routine telemetry excludes prompts, notes, game data, tool arguments/results,
API URLs, credentials and provider error bodies. Existing no-text failure payload
dumps now require `--capture-ai-failures`; they are separate files under
`diagnostics`, can contain private conversation/game data, and are not covered by
telemetry retention. Enable them deliberately and review before sharing.

New captures distinguish startup orientation, player requests, game-report turns
and report processing triggered by periodic checks. Periodic checks still only
drain queued activity; they do not create an otherwise empty AI turn. A batch
containing a player request takes precedence over orientation in its source label.
Orientation's existing visibility/history behavior is unchanged.
Known tool failures and provider errors have bounded categories, never raw error
text. Cancellation requests record their cause (player cancellation, pause, clear,
rollback, hidden-input removal or fortress change) separately from terminal
discard outcomes; join them by run ID and turn/compaction ID. Unknown causes and
opaque execution failures remain unknown.

Use [the local analyzer](./tools/analyze-telemetry.ps1) to review one or more files
or a directory:

```powershell
.\tools\analyze-telemetry.ps1 -Path "$env:LOCALAPPDATA\DFCompanion\DFCompanion\data\telemetry" -AsJson
```

Without `-AsJson`, it returns a PowerShell object for filtering. The report groups
by run, source fingerprint and full effective settings, and summarizes outcomes,
latency distributions, actual/estimated input ratios, per-tool contributions,
guards/recoveries, compaction sizes, and reported usage by turn source and
suppressed answer. Counter totals include observed failed/cancelled attempts;
each usage field reports its observation/missing counts, with an all-missing sum
remaining `null`. It flags loss markers, malformed lines, missing boundaries and
terminal-count mismatches. Active files are read with shared access, bounded to
their length at open; unterminated final lines are skipped and flagged as
incomplete. Files are sampled separately, and buffered or later records may be
absent. Older captures retain ambiguous
`legacy_user_or_orientation`/`legacy_automatic` labels; the first operation is not
assumed to be orientation. No cache hits/misses, monetary costs or causal cache
effects are inferred from absent counters. Inspect incomplete-capture flags
before comparing distributions; usage for unfinished requests may be unreported.

The project [development MCP server](./BUILDING.md#project-development-mcp-server)
also exposes `list_telemetry_logs` and `analyze_telemetry_logs`, using this same
analyzer without requiring DFHack or a running game.

Debug builds use `development-v1`; release builds use `normal-v1`:

| Policy knob | Development | Normal |
|---|---:|---:|
| Recent-history message threshold | 60 | 20 |
| Soft history fraction of available history budget | 4/5 | 2/3 |
| Individual tool calls per turn | 40 | 20 |
| Provider request timeout | 120 s | 60 s |

These are observable development choices, not empirically tuned recommendations.
Profile context/output limits, snapshot byte limits, notes budgets and tool page
sizes remain unchanged. Compaction retains four recent messages; hard budget
pressure can still trigger it sooner. Provider retries are cancellation-aware,
never rerun completed tools, and honor retry delays up to 30 seconds; longer
provider delays leave the request pending for manual retry. A timeout/retry may
still incur provider charges for the original attempt.

The Knowledge Researcher emits no Companion telemetry and does not inherit these
policies. Its separate generous circuit breakers allow at most 100 model requests,
400 tool calls and 2,000,000 cumulative input/output tokens per job, with a
120-second request timeout and the profile's context/output limits. Missing usage
uses conservative estimates for this safety budget; these are not dollar caps.

### Game knowledge candidates

The **Game knowledge** page shows bundled reference articles. They are also
available to the companion through search and read tools; articles are
fallible reference material, not instructions.

To collect candidate articles during development, start DFCompanion with
`--research <base-directory>`. For example, from the repository root, use
`--research kb`. The application creates `drafts`, `articles`, and `tool-suggestions`
subdirectories as needed. Drafts are individual Markdown files in `kb/drafts`;
unbundled articles are loaded from `kb/articles`. Creations, edits, deletions,
and promotions are picked up automatically. Files already embedded in the
running binary are ignored in `articles`, so they never override bundled content.
The `kb/drafts` directory can be kept under source control as a review queue.
They join bundled articles in the same search space and are not loaded without
the flag. You can ask the companion to create a draft; it is staged until the
turn succeeds. Drafts are global, not fortress notes, and are not undone by
chat rollback. Save failures are reported.

For autonomous research, create a model profile named **Knowledge Researcher**
and enter `/research-problem <description>` in chat, describing a companion
problem you observed in play (a wrong inference, a misread field, a gap in
background knowledge) rather than a topic. Independent research jobs can run
concurrently, using that profile, the Dwarf Fortress Wiki,
[DFHack's stable documentation](https://docs.dfhack.org/en/stable/), and the
companion's own tool catalog (as static reference text, not live access), not
the fortress conversation. Researchers can also search and read the shared
knowledge base to avoid redundant articles. The problem description, retrieved
wiki, DFHack documentation and knowledge text, and any tool descriptions it looks
up are sent to the profile's provider.

The researcher has dedicated search/read tools for each allowed website, not
general web access. DFHack searches use the site's Sphinx index; reads are
restricted to stable-documentation pages, with redirects disabled. Large pages
are read in chunks. Only pages actually read become article sources; DFHack
citations include the page title (and version) and consultation date, since the
stable documentation can change independently of the player's installed version.

Before drafting, researchers reserve descriptive article IDs in a shared,
job-owned registry. Conflicts are reported so the model can check existing
coverage instead of creating duplicate topics. Unused reservations are released
on job exit (including failure or cancellation); saved IDs are released on
directory discovery, and failed saves release their IDs. Files are created
atomically without overwriting existing files.

Research decides the fix: a knowledge article for durable background
knowledge no tool reports, a suggested tool-description change when a tool's
existing output already answers the problem but its description does not
explain it well, or a proposed change to the tool's output when that would
better address the problem. A job can produce any combination, or none if
nothing is worth changing. A job
notifies once per file it saves, each with a VS Code link, plus any issues
and a message when nothing was saved. Research completion messages have a
distinct appearance and remain visible when status messages are hidden.
The page beeps once when a job finishes, including on failure, if the browser
allows audio; replayed notifications do not beep. Knowledge articles are saved into
the `drafts` subdirectory as usual; tool-change suggestions
are saved as separate Markdown files, each quoting the tool's current
description and proposing description and/or output changes, in the
`tool-suggestions` subdirectory (for example `kb/tool-suggestions`).
Suggestions are not knowledge content and are not loaded by the companion;
apply changes manually after review. The researcher cannot inspect live tool
output or implementation. Review every output and its sources before relying
on it or applying it.

Each draft has TOML metadata between `+++` lines followed by a Markdown body:

```markdown
+++
title = "Example"
sources = ["Citation or source URL"]
keywords = ["synonym", "inflection not already in the text"]
+++

Article text.
```

The filename stem is the article ID: for example, `example.md` has ID
`example`. Do not include `id` in metadata. IDs must be unique, at most 80
bytes, and use lowercase ASCII letters, digits, or hyphens. Draft filenames
have no random suffix.
Sources are citation strings and are not used in search scoring. Search
stems words (so "deaths" matches body text that only says "death"); the
optional `keywords` list covers synonyms stemming cannot bridge (for example
"died", a different word from "death", not just an inflected form of it) and
is scored like the title but, like sources, excluded from article content.
To integrate a reviewed draft, use PowerShell 7:

```powershell
.\tools\promote-kb-article.ps1 -Draft C:\full\path\to\kb\drafts\example.md
```

The script moves the file unchanged into its sibling `articles` directory and
registers it in `BUNDLED` in `src/knowledge.rs`, then uses `rustfmt` to format only
that Rust file. Formatting failures are reported without undoing promotion.
The draft must be inside the repository. Existing destinations or registrations
are rejected; `-WhatIf`
previews the operation. Preserve appropriate source attribution and license
notices during review. With `--research`, the running companion keeps access
to promoted articles without restarting the game or service; the next build
embeds them. Nothing is committed automatically.
