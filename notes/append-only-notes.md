# Append-only notes and fortress history

Implemented using the existing notebook.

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
  larger text: 128 KiB versus the 16 KiB ordinary-note limit.
- The serialized notebook is bounded to 1 MiB and the combined snapshot and
  decompression allowance to 2 MiB. Existing 768 KiB history-compaction and
  1 MiB history hard thresholds remain unchanged. Split Zstandard/base64
  entries still fit the existing 2 MiB encoded per-entry limit.
- The predefined history does not consume one of the 200 ordinary-note slots.
- Preserve bounded reads and explicit capacity errors. Never silently discard,
  truncate, or replace old entries with a summary.
- Extend ID/allocation and empty-text validation for the predefined history
  note without breaking ordinary `n<number>` IDs or existing saves.
- Recover the current diary before any explicit migration into `fort-history`.

## Implemented tool behavior

- `append_note` inserts a blank line between entries, preserving both the
  existing text and the supplied entry. It stages a delta, not a replacement;
  successful commits apply deltas to current text in the serialized chat loop.
  Concurrent ordinary replacements still retain last-commit-wins semantics.
- Automatic context includes at most 512 characters per note. Search excerpts
  use at most 200 characters, with the same prefix/suffix distinction. Both
  include ownership, protection, character offsets, total size and truncation.
- `read_note` keeps 1,000-character paging and adds `tail: true`, mutually
  exclusive with an explicit offset. Reading beyond the end is an error.
- New sessions, restored legacy notebooks and cleared notebooks have an empty
  protected history when one is absent. Existing history is not overwritten,
  and existing diary notes are not migrated automatically.
- Player `/forget fort-history` empties it without removing its protected
  identity; `/clear-notes` and `/clear-all` recreate an empty history.
- Mandatory AI guidance discourages omnibus working notes and directs diary
  entries to `fort-history`.

## Later follow-up

Add player chat commands to create append-only notes or mark existing notes
append-only. These commands are not part of the initial implementation.
