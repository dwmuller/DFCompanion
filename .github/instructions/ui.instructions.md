---
description: UI instructions for DFCompanion.
applyTo: **/*.html, **/*.css, **/*.js 
---
## UI work

For any change to templates, CSS, JavaScript UI or copy, use the project's UI skills in `.agents/skills/`:

- `dfcompanion-design-system` - tokens, palette, typography, components
- `dfcompanion-chat-ui` - chat, report feed, connection and retry states
- `dfcompanion-settings-forms` - AI model profiles, API key handling, validation
- `dfcompanion-dense-layout` - compact data-heavy screens
- `dfcompanion-responsive-theming` - narrow windows, light/dark themes
- `dfcompanion-accessibility-review` - WCAG 2.2 AA checks; run it before finishing any UI change

## Hard rules

- Never show, log, store in the browser, or put in a URL any API key.
- No remote fonts, scripts or images: the UI must work offline on localhost.
- Do not copy Dwarf Fortress art or branding.
