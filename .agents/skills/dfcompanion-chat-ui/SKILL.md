---
name: dfcompanion-chat-ui
description: Patterns for DFCompanion's chat interface - message layout, distinguishing user, AI and game-report content, pending/sending/failed states, the "Retry failed AI request" flow, the DFHack connection panel, and the opt-in "companion checks in on its own" mode. Use this skill whenever working on the main page, chat box, message list, report feed, connection status, error display, or notification behavior, or whenever the user asks about conversation UX, streaming, retry, or how AI answers should look in this app.
---

# DFCompanion chat UI

## What the app does (design inputs)

- Game events (currently DFHack `REPORT` announcements) arrive and are held in
  memory. **No AI call is made until the user asks a question** - unless "Let
  the companion check in on its own" is ticked (off by default; it uses API
  quota).
- When the user sends a message, accumulated reports plus chat context go to the
  selected AI model profile.
- On failure the app keeps the pending chat and reports and offers **Retry
  failed AI request**.
- Conversation and pending reports live in memory only; they vanish on restart.

The UI must make these facts visible, not surprising.

## Layout

At the top: A combined title and conventionally organized menu bar, providing
access to app-wide actions and navigation.

Then main regions, stacked:

1. **Conversation and notifications**: Submitted user requests, companion replies, and other informational messages.
2. **Chat** (secondary): Composition area for user requests, with some basic
   quick-change AI controls (model selector, persona selector, send button, AI
   pause) and status indicators adjacent or integrated into it.
3. **Chat command output** Conditionally displayed chat command output beolow
   the chat area, echoing the most recently executed command and showing its
   results.

## Message types in Conversation area

| Type | Alignment | Treatment |
|---|---|---|
| User | right or neutral | `--df-surface-2`, no accent |
| Companion (reply to user) | left | `--df-surface`, cyan left border, small gem glyph + "Companion" label |
| Companion (unprompted check-in) | left | same as above plus an "Unprompted" chip so the user knows why it spoke |
| Status/Warning/Tracing/Diagnostic | full width | icon + text + action button; `role="alert"` for errors |

Never style game reports as chat bubbles; they are data and belong in the feed.
When a question is sent, show a compact note under the user message such as
"Sent with 7 reports".

## States to design for (every one needs a visible treatment)

1. **No connection yet**: show the `dfcompanion <token>` command in a monospace
   block with a Copy button and one sentence on where to paste it (the DFHack
   console, with a fortress loaded).
2. **No AI model configured**: empty state linking to "Manage AI models".
   Disable the composer's Send with a reason, not silently.
3. **Idle**: composer ready; hint "Enter to send, Shift+Enter for newline".
4. **Sending**: user message appears immediately, marked pending; a
   typing/working indicator in the companion slot; Send disabled but input still
   editable. If the reply streams, append tokens to one message and keep scroll
   pinned only while the user is at the bottom.
5. **Failed**: keep the user's message and the reports; show the provider's
   error text in plain words, then a primary **Retry failed AI request** button
   and a link to model settings. State clearly that nothing was lost.
6. **Paused by failure**: if auto check-in paused after an error, say so and say
   what resumes it (sending a message or retrying).
7. **Context trimmed**: when old reports were dropped or older turns summarized,
   show a subtle divider: "Earlier conversation summarized".
8. **Restarted**: first load after restart says history is not kept.

## Behavior rules

- Never auto-scroll away from what the user is reading; show a "Jump to latest"
  button instead.
- The composer keeps its text across errors.
- Disable duplicate sends while one is in flight, but let the user queue nothing
  implicitly.
- Render AI text as sanitized Markdown (no raw HTML, links open in a new tab
  with `rel="noopener noreferrer"`). Code and tool output use monospace.
- Unprompted check-ins: sound is a user setting, with a visual equivalent (tab
  title badge). See `dfcompanion-accessibility-review`.
- The player stays in control: no UI that implies the AI can act in the game.
  Phrase suggestions as advice.
- Never display an API key anywhere in the chat UI or error messages; redact if
  a provider error echoes one.

## Copy tone

Plain, brief, second person. "Couldn't reach the model. Your question and 7
reports are still here." Avoid jargon like "inference" or "payload".
