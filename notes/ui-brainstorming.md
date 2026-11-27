# Ideas for UI improvements

The overarching goal is to provide flexibility in model and provider selection
without overhelming non-technical users.

## From a simple query about UI strategy to Gemini:

To keep DFCompanion flexible without overwhelming Dwarf Fortress players, adopt
a "Wizard for Setup, Presets for Play" organizing principle that separates
initial API onboarding from daily gameplay switching. Currently, DFCompanion
exposes low-level plumbing (interaction methods, base URLs, token budgets, and
raw model IDs) right away. Because it uses the Rust genai crate, you can
leverage its provider-neutral abstractions to hide technical routing details
behind player-friendly concepts.

### Progressive Disclosure: "Quick Setup" vs. "Advanced Routing"

Non-technical users easily get tripped up by the difference between a Provider
(Anthropic, OpenAI, Local/Ollama) and an Interaction Method (Chat Completions
vs. Responses API).
- Tier 1 (Default View): Ask for only three things: Provider (OpenAI, Anthropic,
  or Custom/Local), API Key, and Playstyle/Model (e.g., Fast & Cheap vs. Deep
  Strategy). 
- Tier 2 (Collapsible "Advanced" Drawer): Tuck away the Interaction Method, Base
  URL, Total Context Window, Reserved Output Tokens, and System Prompt.
  Auto-populate these based on the Tier 1 selection so players never have to
  touch them unless they are routing through OpenRouter or a local LLM.

### Leverage genai's Capabilities to Reduce Manual Entry

Instead of asking users to read documentation or type exact model slugs:

- Auto-Discover & Filter via genai: Use genai's model-listing capabilities
  (Client::all_model_names or provider-specific model endpoints) immediately
  after a user pastes a valid API key. Filter out non-chat models (like
  embedding, audio, or image models) so the dropdown only shows valid Dwarf
  Fortress advisors.
- Smart Validation on Paste: When a user pastes an API key, detect the prefix
  (sk-ant-... vs. sk-...) to automatically select the provider and pre-fill the
  endpoint before they even click save.
- Abstract Interaction Methods: Let genai's ServiceTarget and AdapterKind handle
  the API protocol silently. Only surface the OpenAI Chat Completions vs. OpenAI
  Responses toggle when a user selects "Custom Endpoint."

### Role-Based Profiles Instead of Raw Model Names

In a game as complex as Dwarf Fortress, players think in terms of cost and
advisory depth rather than API specs.

- Curated Starter Cards: When the profile list is empty, show 2–3 clickable
  starter templates instead of a blank form (e.g., "Quick Advisor" mapped to a
  mini model with Low reasoning, and "Master Tactician" mapped to a flagship
  model with Medium/High reasoning).
- Plain-English Reasoning Effort: Rename technical parameters like Reasoning
  Effort to gameplay-aligned labels, such as Thinking Depth: Instant / Quick /
  Deep, and explain the trade-off right underneath (e.g., "Deep thinking gives
  better siege advice, but costs more per turn and takes longer").

### Separation of "Vault" (Credentials) and "Personas" (Models)

Right now, each model profile manages its own credential entry. If a player
wants to switch between a cheap model for routine mining reports and a smart
model for a goblin siege, they shouldn't have to re-enter their OpenAI key
twice.

- Provider Connections (API Keys): Store credentials at the Provider level
  (e.g., "My OpenAI Account", "My Anthropic Account") in the OS credential
  vault.
- Advisor Profiles (Configurations): Let users create multiple lightweight
  profiles that simply point to an existing Provider Connection, paired with
  their chosen model, thinking depth, and custom system prompt (e.g., "Roleplay
  as a grumpy Urist" vs. "Strict wiki-style mechanic helper").

### In-Context Controls on the Main Chat Screen

Keep the main gameplay screen focused on the fortress rather than configuration:

- One-Click Advisor Switcher: Place a compact dropdown next to the chat input
  that shows the profile nickname and a simple cost/speed badge (e.g., ⚡ Fast or
  🧠 Deep).
- Token Budget Gauge: Instead of raw context-window numbers in settings, show a
  subtle visual bar near the chat box indicating how full the pending DFHack
  report buffer is before older announcements get compacted or dropped.

If you'd like to explore any of these further, I can:
- Sketch a wireframe layout for the streamlined setup modal and main chat header
- Show how to map genai adapter types and model discovery into a clean Rust
  backend state for your web UI
- Help draft plain-English microcopy and tooltips for the token budget and
  reasoning settings
