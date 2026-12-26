---
name: dfcompanion-settings-forms
description: Design and implementation guidance for DFCompanion's settings and form screens, especially the "Manage AI models" page - provider presets, interaction method, API URL, model ID, system text, token budgets, reasoning effort, API key handling, validation and error messages. Use this skill whenever creating or editing any form, settings page, model profile editor, dropdown of models, secret or API key field, or validation logic in this repo, and whenever the user asks about form UX, field grouping, or how to handle credentials in the UI.
---

# Settings and forms

## Model profile fields

Each AI model profile has: name, interaction method (OpenAI Chat Completions, OpenAI Responses, Anthropic), API URL, model ID, editable system text, total context-window size, reserved output-token limit, reasoning effort (Provider default, Off, Low, Medium, High), and an API key kept in the OS credential vault.

## Grouping and order

1. **Identity**: Name.
2. **Provider**: Preset picker (a hint only; **Custom** changes nothing), Interaction method, API URL.
3. **Model**: Model ID combobox (suggestions + free text) with a **Refresh models** button; reasoning effort.
4. **Limits**: Context window size, reserved output tokens, with a computed "Input budget" line (context minus output) so the relationship is visible.
5. **Behavior**: System text (multi-line, monospace optional, with a Reset to default link).
6. **Credentials**: API key.

Keep the page a single column, labels above fields, max width about 720px. Primary **Save** is sticky at the bottom; secondary **Cancel**; destructive actions live apart in a "Danger zone" group.

## Provider presets

- Selecting a preset fills the name, notes, interaction method, API URL, and model-discovery URL and protocol where needed; every field stays editable.
- Each provider has an optional free-text **Notes** field (up to 4 KiB), saved with the provider and independent of connection confirmation.
- API base URLs end with `/`; custom model-discovery URLs are complete endpoints without an added trailing slash.
- A preset with no custom model-discovery route clears the discovery URL and protocol fields; discovery then appends `models` to the API base URL.
- The preset choice itself is not saved; do not imply it is. Label it "Start from a preset".
- Show where suggestions come from and that model names change; manual entry is always allowed.

## Model refresh

- **Refresh models** is optional. Show progress, then "Found N models" or a plain-language failure.
- Failure never clears existing suggestions or the typed model ID.
- Explain that refresh uses the saved key and that the key is never sent to the browser.

## API key field (security-critical)

- `type="password"`, `autocomplete="off"`, no show/reveal toggle for saved keys.
- Saved state shows a masked placeholder and the text "A key is saved. Leave blank to keep it." Never echo a real key or any part of it.
- **Forget API key** is a separate danger button with a confirm step that names the profile.
- Hint text: keys are stored in the operating system credential vault and sent only to the chosen provider.
- Provide a short "Getting API access" help link; remind users that API billing is separate from chat subscriptions and to set spending limits.
- Do not log, store in localStorage, put in URLs, or include in error text.

## Validation

- Validate on blur and on submit, never on every keystroke for URLs.
- URL: must be HTTPS; HTTP is allowed only for `localhost`/`127.0.0.1`. Message: "Use an https:// address. Plain http:// is only allowed for localhost."
- Numeric fields: integers, sensible min/max, and `output tokens < context window`.
- Model ID required; trim whitespace.
- Inline error under the field, tied with `aria-describedby`, plus an error summary at the top after a failed submit that links to each field.
- Preserve the user's input when an error occurs.

## Privacy notice

On the model selector and near Save, show a short, non-modal note: chatting sends accumulated game reports and chat context to the selected provider; review that provider's privacy and data-use terms. Link to the provider's page, and do not claim the links are current guarantees.

## Feedback

- Save success: inline "Saved" with timestamp, not a toast that vanishes before it is read.
- Deleting a profile requires a confirm dialog naming the profile and noting its saved key is removed.

Use `dfcompanion-design-system` for styling and `dfcompanion-accessibility-review` for the form a11y checks.
