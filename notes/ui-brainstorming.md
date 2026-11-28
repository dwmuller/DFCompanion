# Ideas for UI improvements

The overarching goal is to provide flexibility in model and provider selection
without overhelming non-technical users.

I asked a couple web chat AIs this question:

  I'm working on a domain-specific AI chat client,
  https://github.com/dwmuller/dfcompanion. The intent is to make model and
  provider selection and configuration flexible but tractable for non-technical
  users. Can you generate some ideas on organizing principles for the UI? The
  project uses genai, which has some tools that might help with implementation.

Here are the answers.

## Basic organization answer from Gemini web chat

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

## Basic organization answer from Claude web chat

I'll start by looking at the repo to see what it does and how genai is used.

I read the README. The app already has several good ideas (presets as editable
hints, refresh-able model lists, keys in the OS vault). The remaining friction
is that a "profile" bundles things that change at different rates and need
different expertise. Here are some organizing principles, roughly in order of
how much I think they'd help.

## 1. Separate by rate of change and who decides

Today one profile holds protocol, URL, model ID, system text, token budgets, and
reasoning effort. These belong to three layers:

- **Connection** (set once, rarely touched): provider, API key, base URL,
  interaction method. Treat it as "an account."
- **Model** (changes every few months): which model on that connection, plus its
  context window and output limit.
- **Behavior** (what the player cares about): system text, reasoning effort,
  auto check-in.

A user then picks a connection once and thereafter only touches "how should the
companion behave." Connections also become reusable, so you don't re-enter a key
to try a second model.

## 2. Derive values instead of asking for them

Most fields shouldn't be user inputs when the provider is known. Context window,
output cap, URL, and interaction method can come from a catalog keyed by
provider and model. Show them only under "Custom" or an "Advanced" disclosure. A
good test for each field is whether a non-technical user could possibly know the
right value. For token budgets, the answer is no.

## 3. Choose by intent, resolve to models

Offer tiers like **Fast & cheap / Balanced / Thorough**, and let the
connection's preset map each tier to a concrete model. When a provider ships a
new model, you update the mapping and users' choices stay meaningful. The raw
model ID stays available as an advanced override. The main-page selector
currently leads with the model ID. FGivnWeor this audience I'd lead with the friendly
name and tier, and show the ID in a detail line.

## 4. Assign models to jobs, not just to a profile

Your app already does several distinct jobs: answering chat, unprompted
check-ins, and compaction/summarization. These have different needs. Check-ins
fire every 30 seconds at worst and are exactly where a cheap, fast model makes
sense. Chat answers may deserve a stronger one. A "roles" model works well here:
one default, with optional per-job overrides tucked under Advanced. It also lets
you explain cost in the user's terms ("check-ins use the cheap model").

## 5. Make cost and privacy visible where the choice happens

You already warn that auto check-in uses quota. Go further:

- Show a rough cost or token meter per turn and per session, next to the model
  selector.
- Show a "what will be sent" preview (pending reports plus chat context). This
  is cheap to build, and it addresses the privacy concern directly.
- Attach the privacy-policy link to the connection, not the README, and require
  an acknowledgment when a connection is first used.
- Offer an optional spending ceiling that pauses auto calls, building on your
  existing pause-on-failure behavior.

## 6. Guided setup, then verification

First-run flow: pick a provider → link to "get an API key" → paste key → **Test
connection** → pick a tier → done. The test should make a tiny real call and
translate failures into plain language ("Your key was rejected," "That model
isn't available on your account," "Your account has no credit") instead of
surfacing raw provider errors. Re-run the same check from the main page when a
request fails, so the retry button can say what's actually wrong.

## 7. Treat the model list as perishable data

Your README already says suggestions go stale, and the UI should reflect that:

- Ship the catalog (presets, tier mappings, limits) as data that can update
  separately from app releases, with a "last checked" date.
- When a saved model returns not-found or deprecated, offer a replacement from
  the refreshed list rather than just an error.
- Let users export and import profiles without keys, so a community member can
  share "works well for DF at low cost" and a newcomer can import it.

## 8. Show capabilities as plain-language badges

Rather than exposing flags, annotate models with things like "good at tools,"
"supports adjustable thinking," or "cheap for frequent calls." Hide controls
that don't apply. For example, the reasoning-effort control should be absent or
disabled with an explanation on models that don't support it.

## How genai can help

I'm going from memory of the crate's API, so check these against the version
you're using:

- **Model listing:** genai's client can enumerate model names per adapter, which
  supports your refresh feature and "model not found" recovery.
- **Adapter inference and namespacing:** it can infer the adapter from the model
  name and accepts adapter-prefixed names, which helps with a Custom option
  where the user picks a protocol explicitly.
- **Service target and auth resolvers:** these let you inject base URL,
  per-connection key lookup from the OS vault, and model-name mapping at call
  time. That fits the connection/model separation well, since the connection
  layer can own a resolver and the tier-to-model mapping can resolve just before
  the call.
- **Chat options:** reasoning effort, max tokens, and temperature are passed
  through options. That makes per-job overrides (point 4) straightforward, since
  each job just builds its own options and target.
- **Usage data:** responses carry token usage, which is the basis for the cost
  meter in point 5.

If I had to pick a starting subset, I'd do the connection/model/behavior split,
derived limits, and the Test connection button. They reduce the most confusion
for the least UI. Tiers and per-job roles can follow once that skeleton exists.

Do you have a sense of whether your target users are more likely to already have
an API key, or to be getting one for the first time? That changes how much of
the setup flow should be guided versus assumed.

## Follow-up question on genai specific to Gemini web chat

The follow-up question was:

  
The answer follows:

In genai 0.7, you can build a clean two-stage pipeline: Stage 1 uses
Client::all_model_names with a ProviderConfig to fetch and filter models per
configured provider, and Stage 2 uses a ServiceTargetResolver (or ModelMapper +
AuthResolver) on ClientBuilder to turn a user's high-level advisor selection
into a ready-to-use Client. [1]
(https://crates.io/crates/genai/range/=0.7.0-beta.24), [2]
(https://lib.rs/crates/genai), [3] (https://crates.io/crates/genai)

### Building the Model List (all_model_names + ProviderConfig)

In genai 0.7, Client::all_model_names(adapter_kind, provider_config) dynamically
queries a provider's model-listing endpoint and accepts endpoint and auth
overrides. This means you do not even need a fully configured Client yet to
populate the UI dropdown—you can use a temporary Client::new()? and pass each
configured provider's credentials directly. [1]
(https://github.com/jeremychone/rust-genai/discussions/113), [2]
(https://github.com/jeremychone/rust-genai/discussions/341), [3]
(https://github.com/jeremychone/rust-genai/blob/main/examples/c05-model-names.rs),
[4] (https://lib.rs/crates/genai)

Step-by-Step Discovery Flow

1. Map your UI Provider to an AdapterKind: - Anthropic \(\rightarrow \)
	AdapterKind::Anthropic - OpenAI (Standard) \(\rightarrow \)
	AdapterKind::OpenAI (or AdapterKind::OpenAIResp for Responses API) - Local /
	Custom OpenAI-compatible \(\rightarrow \) AdapterKind::Ollama or a bound
	AdapterKind [1]
	(https://github.com/jeremychone/rust-genai/blob/main/examples/c05-model-names.rs),
	[2] (https://crates.io/crates/genai/range/=0.7.0-beta.24), [3]
	(https://lib.rs/crates/genai)
2. Pass credentials and custom URLs via ProviderConfig: When the user saves or
  tests a Provider Connection, pull the key from Windows Credential Manager (or
  your OS vault) and pass it into all_model_names. [1]
  (https://lib.rs/crates/genai)
3. Filter and Curate for Non-Technical Users: Providers return raw lists
  containing embedding models, TTS/whisper models, and dated snapshots. Filter
  those out in Rust and tag the remaining chat models with simple UI badges
  (e.g., Fast vs. Deep):

```rust
use genai::Client;
use genai::adapter::AdapterKind;
use genai::resolver::{AuthData, Endpoint};
// Assuming ProviderConfig is imported from genai::adapter or genai::resolver

pub struct UiModelChoice {
    pub provider_id: String,      // e.g., "my-openai"
    pub adapter_kind: AdapterKind,
    pub model_id: String,         // e.g., "gpt-5.4-mini"
    pub display_label: String,    // e.g., "gpt-5.4-mini (Fast)"
}

pub async fn fetch_chat_models(
    provider_id: &str,
    adapter_kind: AdapterKind,
    api_key: Option<String>,
    custom_url: Option<String>,
) -> genai::Result<Vec<UiModelChoice>> {
    let client = Client::new()?;

    // Build ProviderConfig with auth & optional endpoint overrides
    let mut config = ProviderConfig::default();
    if let Some(key) = api_key {
        config = config.with_auth(AuthData::from_single(key));
    }
    if let Some(url) = custom_url {
        config = config.with_endpoint(Endpoint::from_owned(url));
    }

    let raw_models = client.all_model_names(adapter_kind, Some(config)).await?;

    // Filter out non-chat models (embeddings, audio, image, moderation)
    let chat_models = raw_models
        .into_iter()
        .filter(|m| is_suitable_for_df_chat(m))
        .map(|model_id| UiModelChoice {
            provider_id: provider_id.to_string(),
            adapter_kind,
            display_label: format_friendly_label(&model_id),
            model_id,
        })
        .collect();

    Ok(chat_models)
}

fn is_suitable_for_df_chat(model: &str) -> bool {
    let lower = model.to_lowercase();
    !lower.contains("embed")
        && !lower.contains("whisper")
        && !lower.contains("tts")
        && !lower.contains("dall-e")
        && !lower.contains("moderation")
        && !lower.contains("realtime")
}
```

Use code with caution.

(Note: If discovery fails—for example, on a custom proxy that doesn't implement
/v1/models—fall back gracefully to your curated starter model IDs so the user
isn't blocked.)

### Translating a User Selection into a Client via Resolvers

Once the user picks an Advisor Profile (e.g., "Master Tactician" \(\rightarrow
\) Provider "my-anthropic", Model "claude-sonnet-5-5"), genai 0.7 gives you two
clean ways to wire up ClientBuilder depending on how much control you need. [1]
(https://crates.io/crates/genai), [2] (https://docs.rs/genai)

#### Option A: ServiceTargetResolver (Recommended for Multi-Provider + Custom URLs)

A ServiceTarget bundles three things into one atomic resolution step: ModelIden
(the AdapterKind + exact model name), AuthData (the API key from your OS vault),
and Endpoint (the default or custom base URL). [1]
(https://crates.io/crates/genai/range/=0.7.0-beta.24), [2]
(https://crates.io/crates/genai) Using ServiceTargetResolver solves a major
headache for non-technical users: it bypasses genai's default prefix-guessing
rules. If a user runs a local Llama model or uses a custom OpenRouter/proxy
endpoint, genai won't accidentally guess AdapterKind::Ollama when you already
know they selected an OpenAI-compatible provider. [1]
(https://crates.io/crates/genai/range/=0.7.0-beta.24), [2]
(https://lib.rs/crates/genai)

```rust
use genai::Client;
use genai::adapter::AdapterKind;
use genai::resolver::{AuthData, Endpoint, ServiceTargetResolver};
use genai::{ModelIden, ServiceTarget};

pub struct ActiveAdvisorConfig {
    pub adapter_kind: AdapterKind,
    pub model_id: String,
    pub custom_base_url: Option<String>,
    pub api_key: Option<String>, // Fetched from Windows Credential Manager
}

pub fn build_client_for_advisor(cfg: ActiveAdvisorConfig) -> genai::Result<Client> {
    let target_resolver = ServiceTargetResolver::from_resolver_fn(
        move |_model_iden: ModelIden| -> Result<ServiceTarget, genai::resolver::Error> {
            // 1. Force the exact AdapterKind and model ID from the user's profile
            let model = ModelIden::new(cfg.adapter_kind, cfg.model_id.clone());

            // 2. Supply the credential retrieved from the OS vault
            let auth = match &cfg.api_key {
                Some(key) if !key.is_empty() => AuthData::from_single(key.clone()),
                _ => AuthData::None, // Useful for local Ollama without auth
            };

            // 3. Use custom endpoint if set, otherwise fall back to adapter default
            let endpoint = match &cfg.custom_base_url {
                Some(url) if !url.is_empty() => Endpoint::from_owned(url.clone()),
                _ => cfg.adapter_kind.default_endpoint(),
            };

            Ok(ServiceTarget {
                model,
                auth,
                endpoint,
            })
        },
    );

    Client::builder()
        .with_service_target_resolver(target_resolver)
        .build()
}
```

Use code with caution.

#### Option B: ModelMapper + AuthResolver (Best for Role-Based Aliases)

If you want your application logic to send friendly aliases like "advisor-fast"
or "advisor-deep" in ChatRequest, and let genai translate them behind the
scenes: [1] (https://www.youtube.com/watch?v=5Enfcwrl7pE&t=12), [2]
(https://github.com/jeremychone/rust-genai/blob/main/examples/c03-mapper.rs)

1. ModelMapper intercepts "advisor-fast" and maps it to ModelIden::new(AdapterKind::OpenAI, "gpt-5.4-mini").
2. AuthResolver inspects the resolved ModelIden (or AdapterKind) and fetches the matching API key from your OS credential store. [1] (https://github.com/jeremychone/rust-genai), [2] (https://www.youtube.com/watch?v=5Enfcwrl7pE&t=12), [3] (https://github.com/jeremychone/rust-genai/blob/main/examples/c03-mapper.rs), [4] (https://docs.rs/genai)

### Executing Requests Cleanly (ModelSpec & ChatOptions)

In genai 0.7, you can also pass a ModelSpec (which can be a plain string, an
explicit ModelIden, or a full ServiceTarget) directly when calling
client.exec_chat(...). [1]
(https://crates.io/crates/genai/range/=0.7.0-beta.24), [2]
(https://lib.rs/crates/genai) Combining ServiceTargetResolver with per-request
ChatOptions keeps your chat loop completely decoupled from provider quirks:

- Reasoning Effort: Map your UI's "Thinking Depth" toggle (Instant / Quick /
  Deep) to ChatOptions::default().with_reasoning_effort(...). genai 0.7
  automatically translates ReasoningEffort into the right wire format for OpenAI
  Responses, Anthropic, or Gemini.
- OpenAI Chat vs. Responses: If a user switches between OpenAI Chat Completions
  and OpenAI Responses in Advanced Settings, your profile just flips
  AdapterKind::OpenAI vs. AdapterKind::OpenAIResp—the rest of your Client and
  ChatRequest code stays identical. [1]
  (https://github.com/AdamStrojek/rust-agentai), [2]
  (https://crates.io/crates/genai), [3]
  (https://crates.io/crates/genai/range/=0.7.0-beta.24)

If you'd like to dive deeper into the Rust implementation, I can:

- Show how to structure asynchronous AuthResolver / ServiceTargetResolver
  closures if you want to query Windows Credential Manager lazily on request
  rather than holding keys in memory
- Write a helper for mapping genai 0.7 ReasoningEffort and token limits across
  Anthropic and OpenAI ResponsesOutline how to handle OpenRouter or custom
  OpenAI-compatible endpoints using ClientBuilder::with_adapter_kind

## Rough implementation roadmap

The goal is to introduce the most useful simplifications early without making
provider flexibility or dynamic routing unnecessarily difficult. The exact
order may move as implementation questions are answered, but these phases keep
unstable and expensive ideas behind a stable foundation.

### Phase 1: Separate connections, models, and behavior

#### 1. Define the configuration data model

- Replace the single bundle of provider, credential, model, and behavior fields
  with stable concepts for provider accounts, model choices, and Personas.
- Define the minimum persisted fields for an account: stable ID, display name,
  provider preset or custom kind, base URL, interaction method, and credential
  lookup key.
- Define the minimum persisted fields for a model choice: stable ID, scoped
  model name, account or provider resolution, context window, output limit, and
  known capabilities.
- Define Persona fields: stable ID, display name, model choice, reasoning level,
  system text, and future behavior overrides. Keep persona state separate from
  connection credentials.
- Decide whether model choices are persisted objects, catalog selections with
  saved metadata snapshots, or references to scoped model names. Do this before
  updating repositories or call-time resolution.

#### 2. Separate credential storage

- Add account-scoped credential entries in the OS vault and stop using Persona or
  profile IDs as credential identities.
- Add repository operations to check, save, retrieve, and forget account
  credentials.
- Preserve the existing profile-key names during migration so a failed migration
  does not discard or lock users out of credentials.
- Decide how missing, invalid, or inaccessible vault entries are represented
  to the UI and runtime. Keep provider calls gated on a resolved credential.
- Add tests for shared-account credentials, forgetting one account, duplicate
  display names, vault rollback, and migration from the existing format.

#### 3. Migrate existing saved profiles

- Load old profile records without keys and validate them during repository
  startup.
- Create one provider account for each existing profile and attach the profile
  to that account in memory and in persisted data.
- Re-key or duplicate each existing profile credential to the account after a
  successful migration, then remove the old profile credential only if rollback
  is no longer needed.
- Preserve unknown future fields and provider values where practical; do not
  make the migration fail on harmless metadata differences.
- Add a migration test that starts with a current-style profile, verifies the
  split account and Persona, and proves credentials remain usable.
- Decide whether the migration is performed in-place or through an explicit
  versioned repository format. Prefer an explicit format version with a safe,
  measurable transition.

#### 4. Resolve connections and models for AI calls

- Move provider construction, key lookup, URL resolution, and interaction-method
  selection behind account/model resolution objects.
- Have a Persona resolve to a concrete scoped model and provider account only
  at the call boundary.
- Ensure custom endpoints can still override the provider base and protocol.
- Keep call and compaction code operating through the existing AI configuration
  abstraction if it is temporary, but avoid extending that abstraction with
  duplicate account or Persona fields.
- Add tests for switching models, switching accounts, missing credentials,
  custom endpoints, and no active selection.

#### 5. Rebuild provider and Persona management

- Add account management for add, edit, test, forget-key, and delete.
- Add Persona management for create, duplicate, edit, activate, rename, and
  delete.
- Make model selection contextual: show the current scoped model and a small
  relevant list for the selected account.
- Add a separate optional model-browsing dialog for provider/account, speed,
  cost, reasoning, tool support, and context-size filters.
- Keep interaction methods, base URLs, raw model IDs, context windows, output
  limits, and system text behind Advanced or a clearly separated expert path.
- Preserve the existing compact active-Persona selector in chat.
- Add HTMX-focused web tests before introducing custom JavaScript behavior.

#### 6. Establish the model metadata boundary

- Separate provider-discovered facts from maintained or AI-summarized catalog
  estimates.
- Record freshness, source, and confidence for catalog values instead of
  presenting unverified fields as exact data.
- Start with a small, reviewed provider/model preset catalog and provider model
  discovery. Defer a comprehensive browser until the catalog format and update
  workflow have stabilized.
- Define how stale models, deprecated IDs, and newly available models are
  surfaced and replaced.
- Allow useful provider-discovered metadata to update independently from app
  releases, but keep application behavior based on durable defaults.

#### 7. Verify the foundation

- Verify existing configuration, key, active-selection, chat, and compaction
  behavior against the split data model.
- Add Rust repository tests, web fragment tests, and focused end-to-end tests
  for account reuse and migration.
- Verify one account can serve multiple Personas and one Persona can switch
  models/accounts without re-entering credentials.
- Verify credential failure, vault unavailable, deleted account, stale model,
  custom endpoint, and migration-failure paths.
- Record this architecture in `notes/architecture.md` only after the data model
  and migration shape are stable.

### Phase 2: Guided setup and basic progress disclosure

- Add a first-run setup flow that supports both first-time API-key users and
  users who already have a connection.
- For first-time users, guide them through provider selection, obtaining and
  pasting a key, testing the connection, and choosing a starter tier.
- Add a reusable provider/model catalog for presets, common model IDs, context
  windows, output limits, and supported reasoning options.
- Replace raw model-first presentation with friendly profile names and plain
  badges such as Fast, Balanced, or Thorough.
- Keep interaction methods, base URLs, token budgets, raw model IDs, and system
  prompts in an Advanced section or behind the existing custom-preset path.
- Improve setup and request failures by translating provider and network errors
  into player-facing explanations. Add a Test connection action that uses a
  deliberately tiny real request.

### Phase 3: Usage, cost, and context visibility

- Add persistent per-turn usage reporting using the provider-reported prompt,
  completion, cache, and total token counts already available from genai.
- Show cost estimates only when reliable price data is available. Otherwise,
  surface actual or estimated token usage, cache activity, and session totals.
- Add a subtle pending-context gauge to the chat screen, showing progress toward
  compaction or context limits rather than raw window numbers.
- Show what will be sent with the next turn, especially pending DFHack reports,
  conversation history, tool schemas, and notes.
- Expose automatic-turn usage and offer a warning or pause before it accumulates
  unexpectedly.
- Add spending ceilings or a per-session pause only after provider usage and
  cost accounting have been made dependable.

### Phase 4: Dynamic routing and per-job behavior

- Define per-job routing policies for chat answers, automatic check-ins,
  game-report processing, and history compaction.
- Start with simple tier rules, for example Fast for frequent reports and
  Thorough for explicitly asked strategy or siege analysis.
- Let a profile select a default route while optional per-job overrides remain
  under Advanced.
- When a model is unavailable or deprecated, offer a refreshed replacement from
  the catalog instead of only reporting an error.
- Update provider/model mappings independently from application releases if the
  catalog proves valuable enough to maintain remotely or through a separately
  updated local data source.

### Phase 5: Agent framework evaluation

The agentai crate should be investigated as an incremental option, not adopted
as a wholesale rewrite of the current AI loop.

- Create a small proof of concept for game-report or compaction processing.
- Measure wall-clock latency, token usage, retries, cancellation, cost limits,
  context trimming, provider compatibility, and DeepSeek behavior.
- Verify that the proof preserves pending context, non-blocking queue behavior,
  tool limits, history compaction, and rollback semantics.
- Favor a narrow integration or keep application-owned orchestration if agentai
  cannot satisfy those properties without a layer of adapters or workarounds.
- Because agentai explicitly describes unstable APIs and frequent interface
  changes, pin and revisit it deliberately rather than making it a dependency
  of the core loop prematurely.

### Phase 6: Sharing and recovery

- Let users export and import advisor profiles without API keys.
- Let community members share tested profile bundles containing friendly names,
  tier mappings, behavior text, and model recommendations.
- Detect stale or missing models and guide users through replacement.
- Add a stable "reset to starter profile" action and preserve user-created
  profiles.