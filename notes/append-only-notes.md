# Append-only notes and fortress history

Agreed direction; implementation is pending.

## Approach

Reuse the notebook's storage, tools, ownership, persistence, and rollback
machinery rather than implementing a separate fortress-history store.

- Add an append-only designation independent of player/companion ownership.
  Existing saved notes default to ordinary editable notes.
- Add `append_note(id, text)` for companion-owned notes, including ordinary
  editable notes. The AI cannot replace, delete, or remove protection from an
  append-only note. Player-owned notes remain protected from AI changes.
- Initially only an application-created note with the well-known ID
  `fort-history` uses append-only mode. Create it empty when absent; do not
  overwrite restored contents or guess which existing note is a diary.
  Personas decide whether and how to contribute narrative.
- Corrections to history are appended, not silently substituted into earlier
  entries. Mutable notes remain available for current working knowledge.
- Explicit player clearing/reset and ordinary turn/game rollback semantics
  remain available; append-only is not immunity from those operations.

## Concurrency and persistence

- Serialize appends with locking/queuing, preserving first-come-first-served
  order and never losing an accepted append.
- Apply each append to the current text while holding the relevant lock.
  Do not implement it as a stale read followed by a whole-note replacement.
- Preserve existing turn staging: failed/cancelled turns do not commit their
  note changes. Serialize successful commits and preserve every committed
  append when the notebook changes concurrently.
- Persist accepted changes through the existing save machinery, with explicit
  errors rather than silent truncation or success-shaped failures.

## Prompt context and reads

- Do not automatically include entire notes in `notes_context`.
- Include a relatively short prefix for ordinary notes and a similarly bounded
  suffix for append-only notes, within the overall prompt budget.
- Identify each excerpt's note ID, ownership, append-only status, and incomplete
  coverage so a prefix/suffix cannot be mistaken for the complete note.
- Keep full contents available through paged reads. Make inspecting the recent
  tail inexpensive, without rereading an entire diary before appending.

## Growth and compatibility

- Treat append-only mode as an expectation of growth: allow substantially
  larger text than the current 16 KiB ordinary-note limit.
- Choose the larger bound together with serialized notebook, snapshot, and
  decompression limits so valid history remains saveable and loadable.
- Preserve bounded reads and explicit capacity errors. Never silently discard,
  truncate, or replace old entries with a summary.
- Extend ID/allocation and empty-text validation for the predefined history
  note without breaking ordinary `n<number>` IDs or existing saves.
- Recover the current diary before any explicit migration into `fort-history`.

## Later follow-up

Add player chat commands to create append-only notes or mark existing notes
append-only. These commands are not part of the initial implementation.
