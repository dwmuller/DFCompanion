# DFCompanion UI Improvement Plan (revision 2)

This plan comes from a UI review of DFCompanion (main view, menus, quick menus, filter popup, all settings dialogs). Revision 2 includes the planning agent's code review and the user's decisions on it.

## How to work this plan

- **First:** commit this plan file to the repository and track progress in `notes/current-status.md`.
- Work in the scratch branch, **one phase at a time, in order**.
- Some items may already be done. Before starting an item, check the current code and skip it if it's already finished. Mention any skipped items in the phase report.
- Commit in the scratch branch as often as you like. Commits inside a phase don't need to be tidy: the user squash-merges each finished phase into main and then resets the scratch branch.
- **At the end of each phase, STOP.** Make sure the app builds, existing tests pass, and all work is committed. Then report the following. Write it so it can serve as the squash-merge commit message, starting with a one-line summary naming the phase (e.g. `UI plan phase 2: dialog fixes`):
  - what changed
  - items skipped (already done)
  - anything left open or uncertain
  - a short manual test checklist for the user

  Do not start the next phase until the user says to. At that point the scratch branch will have been reset onto the updated main.
- Keep each phase self-contained: the app must be fully usable at every checkpoint. No half-migrated UI.
- Don't change behavior beyond what an item describes. Keep every existing feature, including:
  - unsaved-change markers
  - orphaned/unassigned API key handling
  - OS credential vault storage
  - the connection-change safeguard
  - per-fortress Persona with "Use global" inheritance
  - the friendly game-date / save-time restore notice (commit `26b2a02`)
- Phases 4 and 5 must update `notes/architecture.md` to describe the new window and settings behavior.
- Items marked **DESIGN FIRST** are not implementation tasks. Before the phase that would use them, write a short proposal and stop for the user's approval.

### Standing rules (apply to all phases)

1. **Never underline menu items or style them as web links.** Menu items are plain text.
2. Use one visual style for each control type across the app: checkboxes, buttons, collapsible headers, focus outlines.
3. **Accessibility must not regress.** Hover text alone is never the only way to get an explanation, because keyboard, touch and screen-reader users can't reliably reach it.
   - Every hover text also has a hidden description that screen readers announce.
   - Every icon-only button has an accessible name.
   - Disabled items can't be focused, so their explanation must come from something that can be, such as a "?" button.
4. **"?" help buttons are fine anywhere hover text alone can't do the job**, including inside menus (e.g. explaining why a menu item is disabled). Don't add a "?" where hover text plus a hidden description is enough.
5. **Status labels describe the state, and buttons describe the action.** Never combine them (e.g. not "⏸ Running").
6. Models are global only (never per fortress). Do not add per-fortress model selection.
7. Currency is display-only (no conversion).
8. **Settings screens are grouped by user task, not by storage file.** A page may read and write more than one store. Each control must still save to its correct store, and each page must say how it saves.

### Where settings data lives (for reference)

| Store | Contents | Settings page(s) |
|---|---|---|
| `ai-configurations.json` | providers, model profiles, personas, active model, default persona | Personas, Model profiles, Providers, General |
| `settings.json` | global settings (currency, spending limit, enforcement options, …) | General, Spending |
| `<df-root>/dfhack-config/dfcompanion-budget.json` | cumulative estimated spend only | Spending (shown read-only; Reset) |
| OS credential vault | API keys | API keys (saves immediately) |
| fortress save | fortress persona, check-in options | This fortress |

The user may later merge `ai-configurations.json` and `settings.json` and/or move them into `dfhack-config`. That's outside this plan. If it happens, merging the files must not mean an Apply on one page can overwrite another page's saved changes.

---

## Phase 1: Quick fixes and text/formatting

Small, low-risk fixes. No layout restructuring.

| ID | Change |
|---|---|
| S1 | Remove link-style underlines from the Settings menu items (Personas…, Models…, Providers…, API keys…). Check all other menus too. |
| PR1 | Providers list: pluralize correctly ("1 profile", "0 profiles", "2 profiles"). |
| M5b | (Optional) When the restore notice's saved game date equals the current game date, append "No game time has passed." Otherwise leave the current notice from `26b2a02` unchanged. |
| M6 | Main-view cost display: show fewer decimals (e.g. `$0.020 / $0.50`). Keep the "?" help. |
| M8 | Chat input: add placeholder text, e.g. "Ask the companion…". |
| F1 | Filter button: show a visible indicator (dot or highlighted/filled icon) on the closed button whenever any filter option is checked. Include the filter state in its accessible name (e.g. "Filter conversation messages, 1 active"). |
| F2 | Filter popup: add hover text **and** a hidden description to each item (Diagnostic messages, Tracing messages, Automatic prompt text), noting these are technical/debugging aids. |
| G1 | Cumulative estimated expenditure, **both in Global settings and in the spending-limit dialog**: display it formatted (e.g. `$0.0196`) and read-only, with a **Reset** button. Reset takes effect immediately after a confirmation (it doesn't wait for Apply) and writes `dfcompanion-budget.json`. The spending limit stays editable. In the spending-limit dialog, the ways to continue are: raise the limit, or Reset. There, Reset enables Continue but **doesn't resume AI processing by itself** (editing the budget never resumes it). Update the explanation text in both places. |
| G2 | Global settings, spending safeguard fine print: shorten to one sentence ("Checked between turns, so spending can slightly exceed the limit.") and move the rest behind a "?" beside the section heading. |
| G3 | Rename "Currency symbol" to "Currency", with hover text and a hidden description: "Changes how amounts are displayed only." |
| G4 | Rename "Global default Persona" to "Default persona" and "Global active model" to "Model". |
| G6 | Dialog headings must not show a focus box. (Only seen when the Windows 11 screenshot tool is invoked, so this is low priority.) **Keep the existing focus behavior:** dialogs focus their headings on purpose so screen readers announce which dialog opened. Only hide the outline on headings. |
| MO1 | Model profile pricing fields: state the unit in the labels (e.g. "Input price ($ per 1M tokens)"), using the configured currency symbol. |
| D7 | Use one name everywhere for model configurations: **"Model profiles"** (Settings menu item, quick-menu "…management" entry, dialog title, add button). |

Already done; skip: M1a (send/pause accessible names), AK2 (API key field masked), M5 (friendly date, replaced by `26b2a02`).

**Checkpoint 1:** stop and report.

---

## Phase 2: Dialog fixes (only breakage and content that carries over)

The current dialogs are replaced in Phases 4–5. Fix only what is broken, plus content and behavior that will carry over to the new pages. Pure layout polish is deferred to Phase 5.

| ID | Change |
|---|---|
| D3 | Cancel / Apply / OK (and Close) footers are pinned to the bottom of the dialog and always visible. Only the content area scrolls. Currently they scroll out of view in Model profiles and Providers. |
| D4 | Dialog height fits content up to a maximum. No large empty area below the footer (Personas). |
| PE1 | Persona instructions text area: much taller by default (≈12–15 lines) and/or grows with content. Keep it resizable. |
| PR2 | Providers, expanded row: remove the blank area and double divider above "Connection". |
| PR3 | Show the "I understand that changing this connection…" checkbox only after the interaction method or API base URL has actually changed from its saved value. The two similar checkboxes under Model discovery settings appear **only when the server would require them**: the different-origin approval only when the changed model-list URL has a different origin from the chat connection, and the shared-provider confirmation only when discovery settings have changed and more than one profile shares the provider. Saving still requires any checkbox that is shown. |
| AK1 | API keys: make the Credential ID secondary (smaller/muted, or under a "Details" toggle). |
| AK3 | API keys: always show an "Unassigned keys" section, with a "None" empty state, so the feature is discoverable. |
| PE2a | Personas gets **Duplicate persona** (like Model profiles). Button placement is unified in Phase 5. |
| G5 | One checkbox style app-wide (Global settings uses large orange ones; others are small). |

**Checkpoint 2:** stop and report.

---

## Phase 3: Menus and main view

### 3a. Menus

| ID | Change |
|---|---|
| T1 / S4 | Add a **Tools** menu containing: Check mod health…, DFHack connection…, System text sent to the AI…, Tool descriptions sent to the AI…. Remove them from Settings/Help. |
| H1 | Help keeps: Getting started…, Game knowledge, (divider), About DFCompanion…, Third-party licenses. Keep the external-link icons. |
| S2 | Settings menu: divider between general/fortress items and AI configuration items (Personas, Model profiles, Providers, API keys). (Phase 4 replaces this menu; this is an interim fix.) |
| S3 | Settings → Fortress…: **keep the "?" button**, but show it only while the item is disabled (no fortress / outdated plugin). |
| V1 | View menu: add a third theme option, **Match system**, that follows the Windows light/dark setting. |

The "?" beside "Automatically focus chat" in the View menu stays as it is.

### 3b. Main view

| ID | Change |
|---|---|
| M1 | Separate "send" from companion control. Keep only Send (↑) in the chat input. Next to the companion status, show **status text** ("Running", "Waiting for AI response", "Paused" or "Blocked") and a **separate action button** naming what it does: "Pause" when running or waiting for a response, "Resume" when paused. In the blocked state, show that state's existing Resume action instead, and never show "Running." Keep existing accessible names. |
| M2 | Reduce header height: smaller logo aligned with the menu bar (or removed), and remove or shrink the "Conversation and notifications" heading. Move "Copy visible session as Markdown" and the filter button into a compact icon toolbar at the top-right of the conversation pane. Copy becomes an icon button with an accessible name and hover text. |
| M3 | Persona and Model buttons become compact chips aligned left, with a ▾ caret, e.g. `Persona: Dahôrk the Collaborator ▾`, `Model: deepseek-flash ▾`. They must not stretch to fill the width. |
| N3 | When a chip label is truncated, the full text appears in hover text and the accessible name. Consider showing the provider as smaller secondary text. |
| M4 | Add a thin status bar at the bottom of the window: fortress status + name, estimated cost / limit, and companion status from M1 if it fits better there. Remove those items from the Chat header. **No game date** (not available in the UI today; not worth new data plumbing). |
| G7 | Make the cost in the status bar a button that opens Global settings (the Spending page after Phase 4). |
| M7 | At medium/wide widths, let conversation bubbles use the available width up to a comfortable maximum reading width, so there's no unexplained gap before the scrollbar. |
| N1/N2/N4 | Check a narrow window (~650px): the toolbar must not take its own row, status must not wrap awkwardly, and the header stays compact. |

**Checkpoint 3:** stop and report. (The agent may propose splitting 3a and 3b into two checkpoints.)

---

## Phase 4a: Second-window infrastructure (no settings pages moved yet)

Build and test the plumbing a separate Settings window needs, using a placeholder Settings window (e.g. one page showing a few read-only values plus one editable setting). Existing settings dialogs stay in use and must keep working.

| ID | Change |
|---|---|
| W1 | Settings is a separate native window that doesn't block the main one. **Only one copy:** opening Settings again brings it to the front. |
| W2 | **Server-pushed change events** to every open window. Any saved change (from a quick menu, a dialog, the Settings window, or a fortress load/unload) refreshes the other window. Quick menus and the status bar update after saves made in Settings. Settings updates after quick-menu changes and fortress changes. |
| W3 | **Simultaneous edits:** applies to values the main window can also change (active model, fortress Persona, budget settings). When a change event arrives for such a value the user *hasn't edited* on an open page, the page updates silently. If the user *has* edited it, the page shows "Changed elsewhere since you started editing" with **Keep mine** / **Use the new value**. A save is never silently overwritten or rejected without telling the user why. Lists (Personas, Model profiles, Providers) keep today's whole-list conflict rejection, with a clear message. **Exception:** if the fortress changes while "This fortress" has edits, don't offer Keep mine; keep today's behavior (the edits can't be saved and must be discarded). |
| W4 | **Closing with unsaved drafts:** add messaging between Rust and the page so closing the Settings window with unsaved drafts asks **Save all / Discard / Cancel**. Closing the **main** window while Settings has unsaved drafts asks the same question once, then closes both. (Ref: `dfcompanion-window/src/windows.rs` currently discards the page on close.) |
| W5 | Remember the Settings window's size and position (can be a follow-up if costly; say so in the report). |
| W6 | `--no-window` mode: **DESIGN FIRST.** Propose how Settings opens (e.g. as its own browser tab / route) and stop for approval before implementing. |
| W7 | The spending-limit dialog (shown when the safeguard triggers) appears in the **main** window, with a link that opens the Spending page in Settings. Its existing "Open model profiles…" link (shown when model pricing is missing) opens the Model profiles page in Settings once that page moves there (Phase 4b). |

**Checkpoint 4a:** stop and report. Include how to test conflicts and closing with unsaved drafts. Update `notes/architecture.md`.

---

## Phase 4b: Move settings pages into the Settings window

Move the existing dialog content into the Settings window **largely as-is** (collapsible lists are acceptable for now), then remove the old dialogs.

| ID | Change |
|---|---|
| S5 | Left sidebar pages: **General · This fortress · Personas · Model profiles · Providers · API keys · Spending.** General = currency, default persona, model, other global options. Spending = the spending safeguard and cumulative expenditure (G1). |
| S5 | "This fortress" page: when no fortress (or an outdated plugin) is loaded, show the page in a disabled state with the reason ("Fortress settings are available when a fortress and an updated plugin are loaded. They are saved with that fortress."). Update live via W2. |
| S5 | The Settings menu is replaced by a **Settings…** button in the menu bar that opens the window directly. Quick-menu "Persona management…" / "Model profile management…" open the window on that page. The status-bar cost button (G7) opens Spending. |
| D6 | **Save controls** (revised after live testing): the footer is the same on every page and acts on the whole window: **Apply** saves all drafts, **Close** has W4's prompt. Each page has **Revert page** next to its title (no OK/Cancel). API keys and the expenditure Reset save immediately, and their pages say so near the top. |
| XL4a | Unsaved-changes dot on each sidebar entry with pending edits. Drafts persist when switching pages. |

Remove the old modal dialogs once their pages work. Update `notes/architecture.md`.

**Checkpoint 4b:** stop and report.

---

## Phase 5: List/detail layout and layout polish

Convert Personas, Model profiles, Providers and API keys from collapsible lists to **list on the left, details on the right**. Can be split into one checkpoint per page if the agent judges it large.

| ID | Change |
|---|---|
| D2 | Each collection page has a list of items (name + short summary, e.g. "OpenRouter · anthropic/claude-haiku-5.5", "Key saved") with an add button, and an editor for the selected item next to it. Selecting another item keeps unsaved edits (shown with the unsaved marker). |
| D1 | Remove the "Expand rows with the arrow… Apply saves… OK saves and closes…" paragraphs. Keep page-specific notes that matter, shortened: the built-in None persona (can't be edited or deleted), API key security/billing notes. |
| PE2b | Consistent item actions on every collection page (Duplicate, Delete), in the same position. |
| D5 | Form content and divider lines span the content width consistently. No bright white focus box or stray underline on the item name field. |
| AK4 | Same header/row styling and full-row focus outline as the other pages. |
| AK3b | Unassigned keys appear as their own group in the API keys list. |

Update `notes/architecture.md`.

**Checkpoint 5:** stop and report (or one checkpoint per page).

---

## Phase 6: Cross-links

Connect related items without making users lose their place. Preference order: **show the information in place → fix it in place → small modal to create something new → navigate (last resort)**.

| ID | Change |
|---|---|
| XL1 / MO2 | Model profile editor: show the provider's key facts inline under the provider name (interaction method, key status "Key saved ✓" / "No key saved"). The provider name links to that provider on the Providers page. |
| PR4 | Provider editor: show key status with a "Manage key" link to that provider on the API keys page. |
| XL4b | When a link takes the user to another page, show "← Back to <item name>" at the top of the destination page, returning to the exact item they came from. Unsaved edits on the original page are kept. |
| XL2 | **DESIGN FIRST.** Add an API key inline where it's missing. Applies **only to providers that are already saved** (an unsaved provider has nothing to attach a key to); for unsaved ones, show "Save this provider to add a key." Propose the design and stop for approval. |
| XL3 | **DESIGN FIRST.** "+ New provider…" in provider dropdowns opens a small modal that saves the new provider and returns with it selected. Must not cause a conflict with unrelated pending edits on the Providers page (W3 doesn't provide per-item conflict detection for lists, so the design must address this). Propose the design and stop for approval; may be dropped if it can't be done cleanly. |

**Checkpoint 6:** stop and report. Plan complete.

---

## Decisions log

| Topic | Decision |
|---|---|
| Settings window | Separate native window (keeps the chat live). Built in two phases: 4a infrastructure, 4b page migration. |
| Page save model | Window-level Apply; Revert page on each page; one window-level Close with a Save all / Discard / Cancel prompt. No OK/Cancel. |
| Concurrent edits | For values the main window can also change: silent refresh if untouched, "Changed elsewhere" with Keep mine / Use the new value if edited. Lists keep whole-list conflict rejection. Fortress changes never offer Keep mine. |
| Main window closed with Settings drafts | Prompt once, then close both. |
| Spending-limit dialog | Shown in main window; links to Spending page. |
| Expenditure Reset | Immediate after confirmation, in both Global settings/Spending and the spending-limit dialog. |
| Hover text | Always paired with a hidden description; "?" kept where hover can't be reached (S3 disabled Fortress item, View menu "Automatically focus chat"). |
| Companion control | Status text + separate action button (Pause/Resume); blocked state keeps its own Resume. |
| Restore notice | Keep `26b2a02` version; optional "No game time has passed." |
| Status bar | No game date. |
| Settings grouping | By user task, not by storage file. Possible future file merge/move doesn't change the pages. |

## Considered and intentionally excluded

Do **not** implement these:

- Per-fortress model selection (models stay global).
- Scope suffixes like "(global)" on the Persona chip. The "Use global" checkmark already shows inheritance.
- Replacing the "Conversation copied as Markdown." log line with a temporary confirmation (kept for screen-reader reliability).
- Changes to persona naming (names are user-chosen).
- New hover text for the filter button (already exists: "Filter conversation messages"; F1 only adds state to it).
- Moving API keys inside Provider editors (API keys keep their own page because of the unassigned-keys list; Phase 6 adds cross-links instead).
- Showing the game date in the status bar.
- A full-page Settings view inside the main window (rejected: it would hide the live chat).
