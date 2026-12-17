---
name: dfcompanion-responsive-theming
description: Responsive layout and light/dark theming rules for the DFCompanion web app, which runs locally in a browser tab or half-width window beside Dwarf Fortress. Use this skill whenever adding or changing CSS, layout, breakpoints, theme switching, color-scheme handling, print styles, or when the user mentions narrow windows, second monitor, mobile, dark mode, light mode, theme toggle, or "it looks broken when I resize".
---

# Responsive layout and theming

## Real-world viewports

- Half of a 1080p monitor (about 960x1000) is the primary case, then a full second monitor, then a narrow side-by-side window (about 480px). Phones are a lower priority but must not break.
- Design mobile-first with a few content-driven breakpoints: about 640px (stack to side-by-side chat + feed) and about 1024px (wider feed, optional third column).

## Layout rules

- Use CSS Grid/Flexbox with `minmax()` and `clamp()`; avoid fixed widths. Set `min-width: 0` on flex/grid children that contain long text or code.
- The page never scrolls horizontally. Tables and code blocks scroll inside their own `overflow-x: auto` container.
- Chat composer is pinned to the bottom of the conversation region; the message list is the scroll container.
- Use `dvh` units (with `vh` fallback) for full-height layouts so browser UI chrome does not cut content.
- Below 640px: stacked regions, feed collapses behind a "Reports (N)" disclosure, status bar wraps into two lines.

## Theming

- Tokens come from `dfcompanion-design-system/references/tokens.css`. Components reference only `var(--df-*)`.
- Default follows the OS via `prefers-color-scheme`. Provide a three-way control (System / Dark / Light) that sets `data-theme` on `<html>`; "System" removes the attribute.
- Persist the choice in `localStorage` inside try/catch and apply it in an inline script in `<head>` before first paint to avoid a flash of the wrong theme.
- Declare `color-scheme: dark light` so native controls, scrollbars and form fields match.
- Re-check contrast in both themes. Amber text on light surfaces uses the darker light-theme `--df-accent`; do not reuse the dark-theme amber.
- Images and the logo: provide a version that works on both backgrounds (the rounded-square logo already carries its own background).

## Other preferences

- `prefers-reduced-motion: reduce`: remove transitions and smooth scrolling.
- `prefers-contrast: more`: raise border contrast.
- `forced-colors: active`: keep borders on controls (use `border: 1px solid` rather than shadows alone) so focus and boundaries stay visible.
- Print: hide the composer and controls, show conversation in black on white. Low priority.

## Test matrix before finishing

| Check | How |
|---|---|
| 480, 960, 1440 px widths | Browser devtools responsive mode |
| Dark and light | Toggle control and OS setting |
| 200% browser zoom | No overlap, no horizontal page scroll |
| Reduced motion | Devtools rendering emulation |
| Long unbroken strings (tokens, URLs) | Paste a 200-character string into chat and settings |
