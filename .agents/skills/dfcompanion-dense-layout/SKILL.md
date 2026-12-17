---
name: dfcompanion-dense-layout
description: Layout guidance for information-dense, game-companion style screens in DFCompanion - compact tables, report lists, collapsible sections, sticky headers, scannable data, and sensible defaults. Use this skill whenever designing or restyling lists of game reports, tables, status panels, side panels, or any screen that shows a lot of data at once, or when the user says the UI feels too sparse, too cramped, cluttered, hard to scan, or asks how to organize many items.
---

# Dense, scannable layouts

Dwarf Fortress players are used to rich, text-heavy interfaces and often keep this app on a second monitor or half-screen. Favor information density with clear hierarchy over large whitespace.

## Principles

1. **Scan first, read second.** Put the identifying fact first in each row (game date, category), detail after.
2. **Progressive disclosure.** Default to a compact summary; expand on demand. Remember each section's open/closed state for the session.
3. **One reading axis.** Left-align text and numbers' labels; right-align numeric columns and use `font-variant-numeric: tabular-nums`.
4. **Group, then sort.** Group by category or time; allow sorting only where users have a real reason.
5. **Stable positions.** Updates must not shift content under the pointer; append at one end and keep selected/expanded items in place.

## Concrete defaults

- Row height 28-32px, cell padding 4px 8px, 13px text for tables and feeds (15px for chat).
- Zebra striping off; use 1px row dividers (`--df-border`).
- Sticky table headers and sticky panel titles.
- Truncate long cells with an ellipsis and a `title`/expand control; never truncate the only copy of important text.
- Category as a small chip with an icon plus label; limit to about six distinct categories on screen.
- Timestamps: game date in monospace, relative real-time ("2m ago") as secondary.
- Show counts in collapsed headers ("Combat (12)").

## Handling volume

- A feed can receive hundreds of reports. Cap what is rendered (virtualize or window the list, e.g. latest 200), and say what is hidden: "Showing latest 200 of 540".
- Provide filter chips for category and a text filter. Filters are visible, removable and announce the result count.
- Batch updates (animation-frame or short debounce) so a burst of reports does not thrash layout or screen readers.

## Empty and loading

- Empty table: one sentence saying why it is empty and what fills it ("Reports appear here after you enable the script in DFHack").
- Prefer skeleton rows matching the final row height to spinners.

## Anti-patterns

- Large hero areas, oversized cards, decorative illustration.
- Modal dialogs for information that could be an inline expansion.
- Horizontal scrolling for the whole page; allow it only inside a table or code block.
- Tiny text below 12px.

Use tokens from `dfcompanion-design-system`; check narrow-width behavior with `dfcompanion-responsive-theming`.
