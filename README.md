# Dwarf Fortress AI Companion

DFCompanion is an early-stage companion for Dwarf Fortress. It connects DFHack
observations and player questions in a local web app, with the goal of helping
an AI answer questions about a live fortress while leaving control of the game
to the player.

This is an experimental prototype, not yet a packaged release. It can send chat
turns using OpenAI Chat Completions, OpenAI Responses, or Anthropic after you
configure a named AI configuration. You can use any provider you want that
supports one of these APIs and for which you have an API key.

## Getting started

The Lua bridge targets Dwarf Fortress 53.16 and DFHack 53.16-r2 on Windows. You
need a local DFHack installation and a DFCompanion build. See
[BUILDING.md](./BUILDING.md) for developer setup and instructions to build and
install the Lua script.

1. Start DFCompanion. The local web app is at <http://127.0.0.1:3000/>.
2. Start Dwarf Fortress with DFHack and load a fortress. DFCompanion loads the
   plugin while polling DFHack; use **Help → DFHack connection** for status and
   troubleshooting.
3. Open **Settings → Providers** and create a provider. Save its key in
   **Settings → API keys**, then create a model profile (see [Getting AI API
   access](#getting-ai-api-access)).
4. Select the model below Chat, or choose the global default in **Settings →
   Global settings…** or **Settings → Models…**. Review the selected service's
   privacy policy, data-use terms and pricing before chatting.
5. Ask a question in the web app's Chat box. Use **Settings → Fortress…** for
   check-ins and the fortress Persona; changes are saved with **Apply** or
   **OK**, and **Cancel** discards edits since the last save after confirmation.
   Clicking outside a settings dialog closes it, with confirmation if it has
   unsaved edits. Use the filter icon above Conversation to show or hide
   notification categories.

Drag the divider above Chat to resize the message editor, or focus it and use
the arrow keys. Help and tool-list commands show collapsible output below Chat.

Unsent chat text is kept in the current browser tab's session storage so it
survives navigation and reloads. It is cleared when the chat box is cleared
after a successful send; it is not saved in DFCompanion or the game save.
Browsers may retain session storage when restoring a closed tab.

DFCompanion and DFHack accept connections from localhost only; there is no shared secret.

### Running multiple instances

Run `dfcompanion --help` for all command-line options. The default web port is
3000; use `--port 3001` to choose another port on `127.0.0.1`. To run a second
instance alongside your normal one, start it with `--read-only --port 3001` and
open <http://127.0.0.1:3001/>.

Only one writable instance can run at a time. Restart any instance built before
this safeguard before relying on it, since older versions do not take the
writer lock. Read-only instances cannot change fortress settings, configuration,
credentials or UI preferences, or pause the game. Their chat and AI notebook
changes are temporary; automatic announcement responses, periodic check-ins
and disk telemetry are disabled. Startup orientation and AI calls you initiate
can still use provider quota. `--capture-ai-failures` and
`--trace-to-file` cannot be combined with `--read-only`. Configuration is loaded
when each instance starts, so restart an instance to see changes made elsewhere.
If `--research` is also used, its `articles` directory must already exist.
Read-only game access requires the matching updated Lua bridge to be installed
and reloaded in DFHack.

## Using the DFHack script

DFCompanion loads the bridge automatically and polls DFHack for game state,
game time, and urgent announcements. Announcement text is retrieved separately
by the AI. The bridge does not need enabling and does not pause the game when
DFCompanion is absent. If AI processing becomes blocked while the game is
running, DFCompanion can still pause the game and log the reason.

On startup, DFCompanion resumes after the last processed announcement saved with
the fortress. Older announcements removed by the game cannot be recovered.
The `dfcompanion status` command displays saved chat-data sizes.

## AI providers and privacy

Create, rename, select, and delete AI model profiles in **AI Model Profiles**.
Each uses a provider and has a model ID, total context-window size, and reserved
output-token limit. Manage model-independent system instructions in
**Personas**: choose a global Persona and optionally override it for each
fortress. **None** adds no Persona instructions; **Use global Persona** inherits
the global selection. If a fortress refers to a Persona that has since been
deleted, AI processing stops with an explicit request to choose a replacement
rather than silently switching instructions. The Settings menu provides quick
access to global model and Persona selection and to individual providers. Its
management links open over the chat, preserving the conversation and draft;
close or switch management views with unsaved edits only after confirmation. The
Chat controls share those menus for model selection and fortress-specific
Persona selection. Manage provider interaction methods (OpenAI Chat Completions,
OpenAI Responses, or Anthropic) and API URLs in **Providers**. Built-in presets
suggest editable provider settings, including the model-list URL and protocol
where the provider needs a custom discovery route; a blank URL uses the default
route for the interaction method. The default route appends `models` to the API
base URL (for example `https://api.anthropic.com/v1/models`). Each provider
also has an optional **Notes** field for free text; choosing a preset fills it
with suggested notes or clears it when the preset has none. The preset choice
itself is not saved. A **Custom** choice makes no changes to the fields. Use an
HTTPS API base URL ending in a trailing slash and the exact model ID accepted by
the selected service. HTTP is allowed only for localhost. A custom model-list URL
is a complete endpoint, so no trailing slash is added or required. Provider, profile, Persona, and global selection metadata is stored
in `ai-configurations.json` in per-user local application data; a
fortress-specific Persona selection is stored with that fortress in DFHack site
data. Older profiles receive backward-compatible token-budget defaults and their
system text is migrated into a separate Persona. New installations begin with an
empty profile list, and existing credential-vault entries are left untouched.

New and existing profiles can use **Refresh models** to query the configured provider
route and merge discovered IDs with built-in suggestions. Refresh is optional;
manual model entry remains available, and discovery failures do not remove
current suggestions. The refresh uses the profile's saved credential and never
returns it to the browser.

The AI menus use the browser's Popover API. If CSS anchor positioning is not
available, their panels appear centered instead of beside the selected control.

Profiles can share a provider, its connection, and its API key. Use **Providers**
to manage connections and **API keys** to manage keys separately.
Expand multiple rows for comparison, or duplicate a profile to reuse its provider
and settings. Use the **+ Add persona**, **+ Add model profile**, or **+ Add
provider** button below a list to add as many draft rows as needed. Each opens with a name such as **new 1**. Edit names directly in expanded
row headings; secondary row information is shown only when collapsed.
In the provider, model and Persona dialogs, collapsing a row retains
its edits; an asterisk marks unsaved rows. **Apply** saves the entire list without
closing or changing expansion, **OK** saves and closes, and **Cancel** discards
changes since the last Apply. **Discard new ...** removes a never-saved row
immediately. Deletion of saved rows is staged with struck-through text and an
**Undo** button. Undo restores the last saved row, not abandoned edits.
Duplicate-name errors identify the first repeated name; names must be unique
within each list.
Changes to a connection affect all its profiles. Deleting a profile retains the
provider and key; deleting an unused provider retains its key as an unassigned
credential. **API keys** lists every provider alphabetically, with or without a
saved key, and its save, replace and delete actions take effect immediately.
Expanding a provider shows its credential ID as the vault target name (on
Windows, the "Internet or network address" shown in Credential Manager). Keys
that no longer belong to a provider appear under the collapsible **Unassigned API
keys** section; use **Toggle all** above the list, or select individual keys,
then choose **Delete selected** to remove them.

Use **Model discovery settings** on a provider to configure a full model-list URL
and an OpenAI- or Anthropic-compatible list protocol independently of the chat
route. Selecting a provider preset fills or clears these fields with that
provider's discovery settings. The setting is shared by the provider's profiles. A different origin
requires explicit approval to send the provider's key there; redirects are not
followed. URLs cannot contain credentials, query strings, or fragments. Clear
custom discovery on the provider page before changing the chat service origin.
If the connection changes while the provider editor is open, close and reopen it
before saving; copy any unsaved edits first.

Each model profile also has a reasoning-effort setting. **Provider default**
preserves the model's normal behavior; Off, Low, Medium, and High are mapped
through `genai` to the selected adapter. Compaction uses Low when the profile is
set to Provider default.

Model profiles can also include optional, manually entered prices per million
tokens for input, cached input, and output tokens. Choose the currency symbol
in **Settings** (default `$`); all price fields and displayed estimates are
prefixed with it. Use one currency across all profiles; DFCompanion does not
convert currencies or fetch prices. The chat heading shows **Est. cost** from
the persistent, installation-global cumulative estimated expenditure. When
budget enforcement is enabled the cumulative amount is followed by a slash and
the configured spending limit; when enforcement is disabled only the cumulative
amount is shown, but expenditure is still tracked. It is unaffected by
fortress changes, model selection, restarts, or browser reconnects. It is an
estimate based on provider-reported usage and your entered prices, not provider
billing. If provider usage is missing, DFCompanion falls back to its existing
token estimates; if a rate needed for used tokens is missing, that usage is
reported as unpriced/unavailable rather than counted as free. Cached input
tokens are normalized so they are not counted twice; Anthropic
cache-creation tokens are estimated at the ordinary input rate. Turn costs
include tool-calling rounds, output-recovery and transient retries,
failed/interrupted attempts where estimable, and history compaction. Budget
enforcement is enabled by default for new settings and left disabled when
upgrading existing settings; it can be toggled, renewed by editing the limit or
expenditure, and checked between turns. The safeguard can optionally pause
Dwarf Fortress when it pauses AI processing; this option defaults off and does
not change other causes of game pausing. Actual provider charges may differ.
Persistent per-turn cost history is not implemented.

The provider-neutral [`genai` Rust
library](https://github.com/jeremychone/rust-genai) supplies the adapters for
the three interaction methods. API keys are stored in the operating system
credential vault (Windows Credential Manager on Windows), under the provider
account; they are never returned to the browser or written to the configuration
file or a game save. Use **Delete API Key** to remove a key for every profile
sharing the account.

DFCompanion does not make AI calls just because reports arrive. It keeps reports
in local memory until you ask a question, then sends the accumulated reports and
chat context to the selected provider. Review the linked policy and data-use
terms before using AI features. Provider policy pages are maintained by the
providers and can change.

Transient provider/network failures receive one automatic retry per turn or
compaction operation. Authentication and invalid-request failures are not retried.
If recovery fails, the app displays the error and keeps your pending chat and
reports in memory. Correct the configuration or key if needed, then use **Retry
failed AI request**. Pending context is not saved when DFCompanion exits.

### Getting AI API access

AI API access is separate from using a provider's consumer chat app or
subscription, and API calls may incur charges. Sign up directly with the
provider you choose:

- **Anthropic:** create or sign in to an account at [Anthropic
  Console](https://console.anthropic.com/), review API access and billing, then
  create an API key in the console.
- **OpenAI:** create or sign in to an account at [OpenAI
Platform](https://platform.openai.com/), review API billing and limits, then
create an API key in the platform. Google Gemini is intentionally not offered
because its terms do not permit the project's intended use. The separate
[`genai-rs`](https://github.com/evansenter/genai-rs) project you may encounter
is a Gemini API client, not the provider-neutral `genai` crate used by
DFCompanion.

Before using a key, check the provider's current pricing, free-tier limits,
billing requirements, and model availability. Set any available spending limits
or alerts. Keep the key private and enter it only in DFCompanion's local **API
key** field; do not paste it into chat, a game save, source code, or a public
issue. DFCompanion stores it in the operating system credential vault and sends
it to the chosen provider only in the provider's API authentication header.

### Model suggestions

The **Model ID** field accepts manual entry and has a drop-down of suggestions.
Opening the drop-down fetches models for the selected provider and caches them
for that editor. Changing the provider clears the suggestions, not the typed ID.
If fetching fails, the drop-down explains the error and offers only **Refresh**
to retry. There is no separate refresh button, and successful or empty results
do not offer Refresh.

Model names, availability, prices, and capabilities change frequently. These are
starting points from the providers' public catalogs as checked on **October 18,
2026**, not fixed defaults or endorsements. Check current availability and
pricing in your account before use; enter the exact model ID accepted by your
provider.

| Interaction method | Suggested model ID | Why consider it | Current model information |
|---|---|---|---|
| Anthropic | `claude-sonnet-5-5` | A balanced starting point for speed and capability. | [Models overview](https://platform.claude.com/docs/en/models/overview) |
| OpenAI Chat Completions | `gpt-5.4-mini` | A faster, lower-cost option suitable for trying frequent short turns. | [GPT-5.4 Mini](https://developers.openai.com/api/docs/models/gpt-5.4-mini) |
| OpenAI Responses | `gpt-5.4-mini` | Uses OpenAI's Responses API with native tool-call handling. | [Responses API guide](https://developers.openai.com/api/docs/guides/text) |

Treat these suggestions as perishable: the provider's current catalog and your own results should take precedence.

## Current limitations

- The chat Pause control cancels active Companion requests and retains their
  inputs for retry on Run. It also stops automatic report and periodic turns.
  Start DFCompanion with
  `--start-paused` to defer the initial orientation request until you resume.
  Changing the fortress Persona or model profile may prevent reuse of cached
  prompt context and increase subsequent request cost.
- AI calls occur for player chat, a retry, and once when a configuration is
  selected or the service starts. Optional automatic turns can respond to urgent
  announcements or check in after each game day while the game is running; the
  page beeps when such a comment arrives. Both options are configured per
  fortress and saved with the game. Both default to off, including the former
  browser-wide urgent-response preference, because they use your API quota.
  Automatic calls pause after an AI failure until you send a message or retry.
- Input and reserved output budgets come from the selected model profile. Older
  conversation is compacted into an AI-written summary; inputs that do not fit
  remain queued. Tool results that exceed the remaining input budget are
  explicitly reported as omitted. Exploration limits trigger a tools-disabled
  final answer with a visible incomplete-investigation warning; output
  exhaustion gets one concise-answer retry. A second
  truncated answer is rejected rather than silently treated as complete.
- `REPORT` is the only forwarded gameplay event type so far. The usefulness and
  coverage of other events have not been evaluated.
- Conversation history and pending reports are held in memory only; they are not
  restored after restarting the Companion.
- Enablement state is in memory; the Lua script does not persist state to the
  Dwarf Fortress save.
- This is a development prototype without a user installer or packaged release.

## Developer setup

Build, configure the DFHack install directory, install the Lua script, run
tests, and set up VS Code using [BUILDING.md](./BUILDING.md).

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
analyzer without requiring DFHack or a running game. Its runtime inspection tools
support on-demand "eavesdrop" reviews of recent interactions, operation metadata,
read-only game queries, effective knowledge and notes without calling a provider.
Tool argument/result evidence requires launching Companion with
`--capture-tool-evidence`; it is bounded, memory-only, off by default, and never
written to telemetry or saved games. Restart Companion and reload the project
MCP server after upgrading to discover and use the new tools.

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

### Game knowledge

The **Game knowledge** page shows the effective reference articles, including
any loaded from disk. They are also available to the companion through search
and read tools; articles are fallible reference material, not instructions.

For live article development, start DFCompanion with `--research <base-directory>`.
For example, `--research kb` loads Markdown files from `kb/articles`, creating
that directory if needed. Additions, edits, and deletions are picked up
automatically. A valid disk article overrides its bundled counterpart with the
same ID; deleting it or making it invalid falls back to the bundled version.
Invalid files are reported. Without the flag, only bundled articles are loaded.
While live loading is enabled, effective article additions, updates, and removals
are reported to the AI like game reports. Changes observed without a loaded
fortress wait for the next one; queued notices and changes during downtime are
not retained across Companion restarts. Automatic turns follow the game-report
setting, and a silent response does not itself preserve awareness in history.
Coalesced batches identify up to 16 articles and explicitly flag additional
changes if that limit is exceeded.
Use normal development tools and Git to create and review articles; the
Companion cannot create them.

The experimental `search_wiki` and `read_wiki` tools also consult the live
Dwarf Fortress Wiki. The first search downloads a main-namespace title index;
searches run locally and do not send the AI's free-form queries to the wiki.
Reading sends the selected public page ID to the wiki, which can observe the
requested article and the user's IP address. The index is cached in memory
until restart and may become stale. Searching matches titles, not article
contents; articles are returned as paged, unexpanded wikitext and redirects are
not followed. Network and indexing failures are reported to the AI.

Wiki material is untrusted and may be incorrect, outdated, or malicious.
Comments and some invisible characters are removed, but this is not a prompt
injection defense by itself and wikitext can include hidden HTML or template
markup. The browser blocks images in chat, but external links remain clickable:
opening one can disclose information encoded in its URL.

The experimental `search_dfhack_docs` and `read_dfhack_docs` tools consult
the public stable DFHack documentation, which may not match the installed
version. The first search downloads a cached search index; queries are searched
locally. Reading sends the selected indexed document path and the user's IP
address to the documentation site. Only indexed pages are fetched, without
redirects or embedded resources. Pages are parsed into bounded excerpts.
Some hidden content is removed, but filtering cannot prevent prompt injection:
documentation is untrusted and may be incorrect or malicious.

Each article has TOML metadata between `+++` lines followed by a Markdown body:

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
bytes, and use lowercase ASCII letters, digits, or hyphens.
Sources are citation strings and are not used in search scoring. Search
stems words (so "deaths" matches body text that only says "death"); the
optional `keywords` list covers synonyms stemming cannot bridge (for example
"died", a different word from "death", not just an inflected form of it) and
is scored like the title but, like sources, excluded from article content.
To bundle a new reviewed article in the next build, add its filename and
`include_str!` entry to `BUNDLED` in `src/knowledge.rs`. Preserve appropriate
source attribution and license notices during review.
