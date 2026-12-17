---
name: dfcompanion-accessibility-review
description: Accessibility checklist and review procedure for the DFCompanion web UI. Use this skill whenever building, modifying or reviewing any page, form, dialog, chat view, notification, sound alert, color choice or keyboard interaction in this repo, and whenever the user mentions accessibility, a11y, WCAG, contrast, screen readers, keyboard navigation, focus, ARIA, beeps/sounds, or reduced motion - even if they only say "review my UI" or "make this better for everyone".
---

# DFCompanion accessibility

Target: WCAG 2.2 AA. The user is playing a busy game in another window, so glanceability and non-audio cues matter as much as screen-reader support.

## Review procedure

1. Read the changed templates/CSS/JS.
2. Walk the checklist below and note each failure with file and line.
3. Fix what is clearly wrong; list judgment calls for the author.
4. Report as: **Fixed**, **Needs decision**, **Passed**.

## Checklist

### Structure and semantics
- One `<h1>` per page; headings nest without skipping levels.
- Use landmarks: `<header>`, `<nav>`, `<main>`, and labelled `<section>`/`<aside>` for chat, reports, status.
- Native elements first (`<button>`, `<a>`, `<label>`, `<select>`, `<dialog>`). Add ARIA only when no native element fits.
- Every form control has a visible `<label>` bound with `for`/`id`. Placeholder text is not a label.

### Keyboard
- Everything reachable and operable by keyboard in a logical order; no keyboard traps.
- Visible focus on every focusable element (use `--df-focus`). Never `outline: none` without a replacement.
- Enter sends the chat message; Shift+Enter adds a newline; state this next to the input.
- Dialogs: focus moves in on open, returns to the trigger on close, Esc closes.

### Color and contrast
- Text 4.5:1, large text and UI boundaries 3:1, in both themes.
- Status is never color-only: pair color with an icon and a word.
- Respect `prefers-contrast: more` by strengthening borders if tokens allow.

### Live updates and sound
- New AI replies and errors are announced via `aria-live="polite"` (errors: `role="alert"`). Do not live-announce every incoming game report; offer a "N new reports" summary instead.
- The page beeps when the companion comments on its own. Every sound needs an equivalent visual cue (badge, title change like "(1) DFCompanion") and a mute toggle that persists.
- Do not autoplay audio on page load.

### Motion and timing
- Honor `prefers-reduced-motion`. No flashing content.
- Nothing times out while the user is typing a message or editing settings.

### Forms and errors
- Error messages name the field and the fix, are associated via `aria-describedby`, and receive focus or an announcement on submit.
- Secret fields use `autocomplete="off"` and `type="password"`; do not disable paste.

### Zoom and reflow
- Usable at 200% zoom and 320px width without horizontal scrolling of the main content (code/report blocks may scroll internally).
- Use relative units for text; touch/click targets at least 24x24 CSS px.

## Quick tests to suggest to the author

- Tab through the page with no mouse.
- Zoom to 200%.
- Turn on a screen reader (NVDA on Windows) and send a chat message.
- Run an automated check (axe DevTools or Lighthouse) as a backstop; it catches only a fraction of issues.
