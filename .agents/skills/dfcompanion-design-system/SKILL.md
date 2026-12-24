---
name: dfcompanion-design-system
description: Visual identity and design tokens for the DFCompanion web app (colors, typography, spacing, radii, component styling). Use this skill whenever creating or changing any UI in this repository - HTML/Askama templates, CSS, components, icons, empty states, buttons, panels, or anything a user will see - even if the request doesn't mention "design", "style" or "theme". Also use it when choosing a color, font or spacing value, or when asked to make the UI look consistent or match the logo.
---

# DFCompanion design system

DFCompanion is a local, single-user web app that sits in a browser tab next to
Dwarf Fortress. It should feel like a calm workshop tool: dark, warm, compact
and legible - not a marketing page.

## Identity

- Logo concept: a chat bubble (conversation) holding a pickaxe (dwarven craft)
  and a cyan gem (the AI's insight). Palette comes from it: slate stone, forge
  amber, gem cyan.
- The logo is in `assets/logo.svg`; reuse it as-is for the header mark rather
  than redrawing it. The favicon (`src/web/static/favicon.svg`, with PNG-frame
  `favicon.ico` fallback) is a simplified, higher-contrast version of the same
  mark tuned for small sizes: thicker amber bubble outline, lighter slate tile
  for separation from dark tab bars, plain pickaxe and gem, no sparkle.
- Do not copy Dwarf Fortress art, tilesets, sprites or its logo. Use original
  shapes only. Simple geometric icons are preferred.

## Tokens

All colors, spacing and radii live as CSS custom properties. The full set,
including the light theme, is in `references/tokens.css`. Copy it into the
project's stylesheet once; never hard-code hex values in components.

Roles:

| Role | Token | Use |
|---|---|---|
| Page background | `--df-bg` | body |
| Panel surface | `--df-surface`, `--df-surface-2` | cards, chat panes, inputs |
| Primary accent | `--df-accent` (amber) | primary buttons, focus ring, selected state |
| Insight accent | `--df-gem` (cyan) | AI-authored content, "companion speaking" markers |
| Text | `--df-text`, `--df-text-muted` | body, secondary |
| Danger / ok / warn | `--df-danger`, `--df-ok`, `--df-warn` | status only, always paired with an icon or word |

Rules:
1. Amber means "you can act here" (buttons, focus, selection). Cyan means "the
   AI said/did this". Keep that split consistent so users can tell game reports,
   user input and AI output apart at a glance.
2. Never convey meaning by color alone; add an icon, label or shape.
3. Text on `--df-accent` backgrounds uses `--df-on-accent`, not white.

## Typography

- UI text: system sans stack (`--df-font-ui`). No web-font downloads; the app is
  local and should work offline.
- Game report text and tokens like `dfcompanion <token>`: monospace
  (`--df-font-mono`).
- Base size 15px, line-height 1.5. Scale: 12 / 13 / 15 / 18 / 22. Use at most
  three sizes on one screen.

## Spacing, shape, elevation

- 4px grid: `--df-space-1` (4) through `--df-space-6` (32).
- Radii: 6px controls, 10px panels, pill only for status chips.
- Prefer 1px borders (`--df-border`) over shadows. One soft shadow level is
  allowed for popovers and dialogs.

## Components

- **Primary button**: amber fill, `--df-on-accent` text. One per view region.
- **Secondary button**: transparent, 1px border, text color. **Danger button**
  (e.g. "Forget API key"): outlined in `--df-danger`, filled only inside a
  confirm dialog.
- **Status chip**: pill, icon + short word ("Connected", "Waiting for DFHack",
  "AI error").
- **Panel**: `--df-surface`, 10px radius, 1px border, 12-16px padding, a small
  heading in `--df-text-muted`.
- **Empty state**: one sentence of what to do next plus the exact command or
  button; no decorative illustration needed.

## Motion

Keep it minimal: 120-160ms opacity/transform transitions only. Wrap anything
else in `@media (prefers-reduced-motion: no-preference)`.

## Checklist before finishing a UI change

- Uses tokens only; no new hex values.
- Amber vs cyan roles respected.
- Works in both themes (see the `dfcompanion-responsive-theming` skill).
- Passes the `dfcompanion-accessibility-review` checks.
