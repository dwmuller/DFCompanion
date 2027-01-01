//! HTML rendering for the web UI. All Askama usage lives in this module so the
//! HTTP handlers in `web.rs` deal only in plain data and finished HTML strings.

use std::fmt;

use askama::Template;

use crate::ai_config::{
    CredentialSummary, ManagementRows, ManagementSnapshot, ModelPricing, PersonaDraft,
};
use crate::{
    ai_config::{
        supported_interaction_methods, AiConfiguration, PersonaSummary, ProviderSummary,
        ReasoningMode, TokenBudget,
    },
    ai_providers::ProviderPreset,
    app::{install::InstallStatus, ChatState},
    budget::{format_amount, BudgetStatus, BudgetViolation},
    game_state::{LifecycleState, LifecycleStatus},
    lua_install::{InstallCounts, InstallState},
    notifications::{DisplayMessage, DisplayMessageKind, InputState, NOTIFICATION_HISTORY_LIMIT},
    settings::{Theme, CURRENCY_SYMBOL_CHOICES},
};

#[derive(Clone)]
struct CurrencySymbolOption {
    value: String,
    label: String,
    selected: bool,
}

/// Global currency dropdown shown in the Global settings dialog.
#[derive(Clone)]
struct CurrencySettingView {
    symbol: String,
    options: Vec<CurrencySymbolOption>,
}

impl CurrencySettingView {
    fn new(symbol: &str) -> Self {
        let mut options = CURRENCY_SYMBOL_CHOICES
            .iter()
            .map(|(value, label)| CurrencySymbolOption {
                value: (*value).to_owned(),
                label: (*label).to_owned(),
                selected: *value == symbol,
            })
            .collect::<Vec<_>>();
        if !options.iter().any(|option| option.selected) {
            options.push(CurrencySymbolOption {
                value: symbol.to_owned(),
                label: format!("{symbol} (custom)"),
                selected: true,
            });
        }
        Self {
            symbol: symbol.to_owned(),
            options,
        }
    }
}

struct ManagementModelView {
    values: FormFieldValues,
    provider_id: String,
    provider_name: String,
}

#[derive(Template)]
#[template(path = "management-list.html")]
struct ManagementListTemplate {
    kind: &'static str,
    title: &'static str,
    add_label: &'static str,
    baseline: String,
    personas: Vec<PersonaDraft>,
    new_persona: PersonaDraft,
    providers: Vec<ProviderListItem>,
    new_provider: ProviderListItem,
    models: Vec<ManagementModelView>,
    new_model: FormFieldValues,
    presets: Vec<ProviderPresetOption>,
    saved: bool,
    close: bool,
}

pub(super) fn render_management(
    snapshot: ManagementSnapshot,
    presets: &[ProviderPreset],
    saved: bool,
    close: bool,
    currency_symbol: &str,
) -> Result<String, RenderError> {
    let providers = snapshot
        .providers
        .into_iter()
        .map(ProviderListItem::from_provider)
        .collect::<Result<Vec<_>, _>>()?;
    let mut personas = Vec::new();
    let mut models = Vec::new();
    let (kind, title, add_label) = match snapshot.rows {
        ManagementRows::Personas(rows) => {
            personas = rows;
            ("personas", "Personas", "Add persona")
        }
        ManagementRows::Providers(_) => ("providers", "Providers", "Add provider"),
        ManagementRows::Models(rows) => {
            for row in rows {
                let provider = providers
                    .iter()
                    .find(|a| a.id == row.provider_id)
                    .ok_or_else(|| {
                        RenderError::new("A model profile refers to a missing provider.")
                    })?;
                models.push(ManagementModelView {
                    values: FormFieldValues::new(ModelOptions {
                        id: &row.id,
                        name: &row.name,
                        interaction_method: &provider.interaction_method,
                        url: &provider.url,
                        model_id: &row.model_id,
                        token_budget: TokenBudget {
                            context_window_tokens: row.context_window_tokens,
                            max_output_tokens: row.max_output_tokens,
                        },
                        reasoning_mode: row.reasoning_mode,
                        pricing: ModelPricing {
                            input_per_million: row.input_per_million,
                            cached_input_per_million: row.cached_input_per_million,
                            output_per_million: row.output_per_million,
                        },
                        currency_symbol,
                    }),
                    provider_id: row.provider_id,
                    provider_name: provider.name.clone(),
                });
            }
            ("models", "Model profiles", "Add model profile")
        }
    };
    Ok(ManagementListTemplate {
        kind,
        title,
        add_label,
        baseline: snapshot.baseline,
        personas,
        new_persona: PersonaDraft {
            id: "new".to_owned(),
            name: String::new(),
            persona_text: String::new(),
            deleted: false,
        },
        providers,
        new_provider: ProviderListItem {
            id: "new".to_owned(),
            name: String::new(),
            url: String::new(),
            notes: String::new(),
            interaction_method: "OpenAI".to_owned(),
            interaction_label: String::new(),
            profile_count: 0,
            interaction_methods: provider_method_options(),
            discovery_url: String::new(),
            discovery_protocol: String::new(),
        },
        models,
        new_model: FormFieldValues::new(ModelOptions {
            id: "new",
            name: "",
            interaction_method: "",
            url: "",
            model_id: "",
            token_budget: TokenBudget {
                context_window_tokens: crate::ai_config::DEFAULT_CONTEXT_WINDOW_TOKENS,
                max_output_tokens: crate::ai_config::DEFAULT_MAX_OUTPUT_TOKENS,
            },
            reasoning_mode: ReasoningMode::Default,
            pricing: ModelPricing::default(),
            currency_symbol,
        }),
        presets: provider_preset_options(presets),
        saved,
        close,
    }
    .render()?)
}

#[derive(Template)]
#[template(path = "api-keys.html")]
struct ApiKeysTemplate<'a> {
    providers: Vec<&'a CredentialSummary>,
    unassigned: Vec<&'a CredentialSummary>,
    message: &'a str,
    error: &'a str,
}

pub(super) fn render_api_keys(
    credentials: &[CredentialSummary],
    message: &str,
    error: &str,
) -> Result<String, RenderError> {
    let (unassigned, providers) = credentials
        .iter()
        .partition(|credential| credential.provider_name.is_none());
    Ok(ApiKeysTemplate {
        providers,
        unassigned,
        message,
        error,
    }
    .render()?)
}

#[derive(Template)]
#[template(path = "api-key-row.html")]
struct ApiKeyRowTemplate<'a> {
    credential: &'a CredentialSummary,
    message: &'a str,
    error: &'a str,
}

pub(super) fn render_api_key(
    credential: &CredentialSummary,
    message: &str,
    error: &str,
) -> Result<String, RenderError> {
    Ok(ApiKeyRowTemplate {
        credential,
        message,
        error,
    }
    .render()?)
}

#[derive(Template)]
#[template(path = "api-key-deleted.html")]
struct ApiKeyDeletedTemplate<'a> {
    id: &'a str,
}

pub(super) fn render_deleted_api_key(id: &str) -> Result<String, RenderError> {
    Ok(ApiKeyDeletedTemplate { id }.render()?)
}

pub(super) fn render_management_error(error: &str) -> Result<String, RenderError> {
    Ok(ManagementErrorTemplate { error }.render()?)
}

#[derive(Template)]
#[template(path = "management-error.html")]
struct ManagementErrorTemplate<'a> {
    error: &'a str,
}

#[derive(Template)]
#[template(path = "knowledge.html")]
struct KnowledgePageTemplate<'a> {
    theme: &'static str,
    articles: &'a [crate::knowledge::Article],
    live_loading: bool,
}

pub fn render_knowledge_page(
    articles: &[crate::knowledge::Article],
    live_loading: bool,
    theme: Theme,
) -> Result<String, RenderError> {
    Ok(KnowledgePageTemplate {
        theme: theme.key(),
        articles,
        live_loading,
    }
    .render()?)
}

#[derive(Debug)]
pub struct RenderError(String);

impl RenderError {
    pub fn new(message: &str) -> Self {
        Self(message.to_owned())
    }
}

impl fmt::Display for RenderError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl From<askama::Error> for RenderError {
    fn from(error: askama::Error) -> Self {
        Self(error.to_string())
    }
}

/// A configuration as shown in the navigation and active-configuration selector.
#[derive(Debug)]
pub struct ConfigurationListItem {
    pub id: String,
    name: String,
    api_key_saved: bool,
}

impl ConfigurationListItem {
    pub(super) fn name(&self) -> &str {
        &self.name
    }

    pub fn from_configuration(configuration: &AiConfiguration, api_key_saved: bool) -> Self {
        Self {
            id: configuration.id.clone(),
            name: configuration.name.clone(),
            api_key_saved,
        }
    }
}

struct InteractionMethodOption {
    value: String,
    label: String,
}

/// Provider details rendered on the provider management page.
pub struct ProviderListItem {
    pub id: String,
    name: String,
    url: String,
    notes: String,
    interaction_method: String,
    interaction_label: String,
    profile_count: usize,
    interaction_methods: Vec<InteractionMethodOption>,
    discovery_url: String,
    discovery_protocol: String,
}

impl ProviderListItem {
    pub fn from_provider(provider: ProviderSummary) -> Result<Self, RenderError> {
        let interaction_method =
            crate::ai_config::supported_interaction_method_name(provider.interaction_method)
                .ok_or_else(|| RenderError::new("Unsupported provider interaction method."))?;
        let interaction_label =
            crate::ai_config::supported_interaction_method_label(provider.interaction_method)
                .ok_or_else(|| RenderError::new("Unsupported provider interaction method."))?;
        Ok(Self {
            id: provider.id,
            name: provider.name,
            url: provider.url,
            notes: provider.notes,
            interaction_method: interaction_method.to_owned(),
            interaction_label: interaction_label.to_owned(),
            profile_count: provider.profile_count,
            interaction_methods: provider_method_options(),
            discovery_url: provider
                .discovery
                .as_ref()
                .map(|discovery| discovery.url.clone())
                .unwrap_or_default(),
            discovery_protocol: provider
                .discovery
                .as_ref()
                .map(|discovery| {
                    crate::ai_config::supported_interaction_method_name(discovery.protocol)
                        .ok_or_else(|| RenderError::new("Unsupported model-list protocol."))
                })
                .transpose()?
                .unwrap_or_default()
                .to_owned(),
        })
    }
}

fn provider_method_options() -> Vec<InteractionMethodOption> {
    supported_interaction_methods()
        .map(|method| InteractionMethodOption {
            value: method.name.to_owned(),
            label: method.label.to_owned(),
        })
        .collect()
}

struct ProviderPresetOption {
    name: String,
}

struct FormFieldValues {
    id: String,
    editing: bool,
    name: String,
    url: String,
    model_id: String,
    context_window_tokens: u32,
    max_output_tokens: u32,
    reasoning_mode: String,
    reasoning_modes: Vec<ReasoningModeOption>,
    interaction_method: String,
    input_per_million: String,
    cached_input_per_million: String,
    output_per_million: String,
    currency_symbol: String,
}

struct ModelOptions<'a> {
    id: &'a str,
    name: &'a str,
    interaction_method: &'a str,
    url: &'a str,
    model_id: &'a str,
    token_budget: TokenBudget,
    reasoning_mode: ReasoningMode,
    pricing: ModelPricing,
    currency_symbol: &'a str,
}

struct ReasoningModeOption {
    value: &'static str,
    label: &'static str,
}

#[derive(Template)]
#[template(path = "model-discovery-result.html")]
struct ModelDiscoveryResultTemplate<'a> {
    id: &'a str,
    models: &'a [String],
    status: &'a str,
    failed: bool,
}

impl FormFieldValues {
    fn new(options: ModelOptions<'_>) -> Self {
        Self {
            id: options.id.to_owned(),
            editing: options.id != "new",
            name: options.name.to_owned(),
            interaction_method: options.interaction_method.to_owned(),
            url: options.url.to_owned(),
            model_id: options.model_id.to_owned(),
            context_window_tokens: options.token_budget.context_window_tokens,
            max_output_tokens: options.token_budget.max_output_tokens,
            reasoning_mode: options.reasoning_mode.name().to_owned(),
            reasoning_modes: ReasoningMode::ALL
                .into_iter()
                .map(|mode| ReasoningModeOption {
                    value: mode.name(),
                    label: mode.label(),
                })
                .collect(),
            input_per_million: price_input(options.pricing.input_per_million),
            cached_input_per_million: price_input(options.pricing.cached_input_per_million),
            output_per_million: price_input(options.pricing.output_per_million),
            currency_symbol: options.currency_symbol.to_owned(),
        }
    }
}

fn price_input(value: Option<f64>) -> String {
    value.map_or_else(String::new, |value| format!("{value}"))
}

#[derive(Template)]
#[template(path = "notification.html")]
struct NotificationTemplate<'a> {
    id: u64,
    kind: &'a str,
    label: &'a str,
    body: &'a str,
    markdown: bool,
    automatic_prefix: Option<&'a str>,
    automatic_suffix: Option<&'a str>,
    input_state: Option<&'a str>,
    rollback_eligible: bool,
    oob: bool,
}

/// An out-of-band replacement for the state badge of an already-rendered
/// notification, used to broadcast a Pending/Processing/Done change without
/// resending the whole message.
#[derive(Template)]
#[template(path = "notification-state.html")]
struct NotificationStateTemplate<'a> {
    id: u64,
    input_state: &'a str,
}

#[derive(Template)]
#[template(path = "chat-sent.html")]
struct ChatSentTemplate<'a> {
    oob: bool,
    value: &'a str,
    chat_autofocus: bool,
}

#[derive(Template)]
#[template(path = "chat-help.html")]
struct ChatHelpTemplate<'a> {
    help: &'a str,
    command: &'a str,
    clear: bool,
    oob: bool,
    value: &'a str,
    chat_autofocus: bool,
}

/// Renders help-style command output shown below the conversation.
pub fn render_chat_help(command: &str, help: &str) -> Result<String, RenderError> {
    Ok(ChatHelpTemplate {
        help,
        command,
        clear: false,
        oob: true,
        value: "",
        chat_autofocus: false,
    }
    .render()?)
}

pub fn render_chat_help_clear() -> Result<String, RenderError> {
    Ok(ChatHelpTemplate {
        help: "",
        command: "",
        clear: true,
        oob: true,
        value: "",
        chat_autofocus: false,
    }
    .render()?)
}

#[derive(Template)]
#[template(path = "help-system-text.html")]
struct HelpSystemTextTemplate<'a> {
    system_text: &'a str,
}

/// Renders the dialog body showing the system text sent with every
/// conversation request.
pub(super) fn render_help_system_text(system_text: &str) -> Result<String, RenderError> {
    Ok(HelpSystemTextTemplate {
        system_text: system_text.trim(),
    }
    .render()?)
}

struct ToolDefinitionView {
    name: String,
    description: String,
    schema: String,
}

#[derive(Template)]
#[template(path = "help-tool-descriptions.html")]
struct HelpToolDescriptionsTemplate<'a> {
    tools: &'a [ToolDefinitionView],
}

/// Renders the dialog body showing the tool definitions sent with every
/// conversation request, as the model receives them.
pub(super) fn render_help_tool_descriptions(
    definitions: &[genai::chat::Tool],
) -> Result<String, RenderError> {
    let tools = definitions
        .iter()
        .map(|definition| ToolDefinitionView {
            name: definition.name.as_str().to_owned(),
            description: definition.description.clone().unwrap_or_default(),
            schema: definition
                .schema
                .as_ref()
                .map(|schema| {
                    serde_json::to_string_pretty(schema).unwrap_or_else(|_| schema.to_string())
                })
                .unwrap_or_default(),
        })
        .collect::<Vec<_>>();
    Ok(HelpToolDescriptionsTemplate { tools: &tools }.render()?)
}

#[derive(Template)]
#[template(path = "rollback-reply.html")]
struct RollbackReplyTemplate<'a> {
    oob: bool,
    value: &'a str,
    chat_autofocus: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct EstimatedCostView {
    total_text: String,
    enforcement_enabled: bool,
    incomplete: bool,
    incomplete_note: String,
}

impl EstimatedCostView {
    pub(super) fn new(
        status: &BudgetStatus,
        enforcement_enabled: bool,
        spending_limit: f64,
        currency_symbol: &str,
    ) -> Self {
        let total_text = if !status.loaded {
            "unavailable".to_owned()
        } else {
            let expenditure = format!("{currency_symbol}{}", format_cost(status.expenditure));
            if enforcement_enabled {
                format!(
                    "{expenditure} / {currency_symbol}{}",
                    format_cost_limit(spending_limit)
                )
            } else {
                expenditure
            }
        };
        let incomplete_note = status.error.clone().unwrap_or_else(|| {
            if status.loaded {
                String::new()
            } else {
                "saved spending has not been loaded".to_owned()
            }
        });
        Self {
            total_text,
            enforcement_enabled,
            incomplete: !incomplete_note.is_empty(),
            incomplete_note,
        }
    }
}

/// Formats a running estimated total with three decimals, so small amounts stay
/// readable (e.g. `0.0196` -> `0.020`) without padding large totals.
fn format_cost(value: f64) -> String {
    if !value.is_finite() {
        return "unavailable".to_owned();
    }
    format!("{:.3}", value.max(0.0))
}

/// Formats the spending limit with two decimals (e.g. `0.5` -> `0.50`).
fn format_cost_limit(value: f64) -> String {
    if !value.is_finite() {
        return "unavailable".to_owned();
    }
    format!("{:.2}", value.max(0.0))
}

#[derive(Template)]
#[template(path = "estimated-cost-content.html")]
struct EstimatedCostContentTemplate {
    estimated_cost: EstimatedCostView,
}

#[derive(Template)]
#[template(path = "estimated-cost-update.html")]
struct EstimatedCostUpdateTemplate {
    estimated_cost: EstimatedCostView,
}

pub(super) fn render_estimated_cost_update(
    view: &EstimatedCostView,
) -> Result<String, RenderError> {
    Ok(EstimatedCostUpdateTemplate {
        estimated_cost: view.clone(),
    }
    .render()?)
}

#[derive(Clone)]
pub(super) struct BudgetSafeguardView {
    pub show_enforcement: bool,
    pub show_pause_game: bool,
    pub enforcement_id: &'static str,
    pub pause_game_id: &'static str,
    pub spending_limit_id: &'static str,
    pub expenditure_id: &'static str,
    pub help_id: &'static str,
    /// Which settings surface the card is shown on; the expenditure Reset
    /// endpoint echoes this back so it can re-render the same variant.
    pub context: &'static str,
    pub enabled: bool,
    pub pause_game: bool,
    pub spending_limit: String,
    pub expenditure: String,
    pub currency_symbol: String,
    pub error: String,
    /// The longer explanation behind the "?" beside the section heading.
    pub more_help: String,
}

impl BudgetSafeguardView {
    pub(super) fn global(
        enabled: bool,
        pause_game: bool,
        spending_limit: f64,
        expenditure: f64,
        currency_symbol: &str,
        error: Option<String>,
    ) -> Self {
        Self {
            show_enforcement: true,
            show_pause_game: true,
            enforcement_id: "budget-enforcement-enabled",
            pause_game_id: "budget-pause-game",
            spending_limit_id: "budget-spending-limit",
            expenditure_id: "budget-expenditure",
            help_id: "budget-settings-help",
            context: "global",
            enabled,
            pause_game,
            spending_limit: format_amount(spending_limit),
            expenditure: format_amount(expenditure),
            currency_symbol: currency_symbol.to_owned(),
            error: error.unwrap_or_default(),
            more_help: Self::more_help_text(true),
        }
    }

    pub(super) fn dialog(
        enabled: bool,
        spending_limit: String,
        expenditure: String,
        currency_symbol: &str,
    ) -> Self {
        Self {
            show_enforcement: false,
            show_pause_game: false,
            enforcement_id: "budget-dialog-enforcement-enabled",
            pause_game_id: "budget-dialog-pause-game",
            spending_limit_id: "budget-dialog-limit",
            expenditure_id: "budget-dialog-expenditure",
            help_id: "budget-dialog-budget-help",
            context: "dialog",
            enabled,
            pause_game: false,
            spending_limit,
            expenditure,
            currency_symbol: currency_symbol.to_owned(),
            error: String::new(),
            more_help: Self::more_help_text(false),
        }
    }

    /// The details behind the "?" on the section heading.
    fn more_help_text(show_pause_game: bool) -> String {
        let mut text = "The spending limit is renewable by raising it or resetting the cumulative expenditure. Expenditure is estimated from configured model pricing and provider usage; actual provider charges may differ. This safeguard applies globally across models and fortresses."
            .to_owned();
        if show_pause_game {
            text.push_str(
                " Pausing the game here applies only when the spending safeguard pauses AI processing and does not change other causes of pausing.",
            );
        }
        text
    }

    pub(super) fn with_error(mut self, error: String) -> Self {
        self.error = error;
        self
    }
}

/// Renders just the spending-safeguard card, e.g. after an immediate Reset.
#[derive(Template)]
#[template(path = "budget-safeguard-card.html")]
struct BudgetSafeguardCardTemplate<'a> {
    budget: &'a BudgetSafeguardView,
}

pub(super) fn render_budget_safeguard_card(
    view: &BudgetSafeguardView,
) -> Result<String, RenderError> {
    Ok(BudgetSafeguardCardTemplate { budget: view }.render()?)
}

#[derive(Clone)]
pub(super) struct BudgetDialogView {
    mode: &'static str,
    title: &'static str,
    explanation: String,
    safeguard: Option<BudgetSafeguardView>,
    saved_expenditure: String,
    saved_spending_limit: String,
    missing_pricing: Vec<&'static str>,
    model_name: String,
    show_open_models: bool,
    show_disable_enforcement: bool,
    error: String,
    status: String,
}

impl BudgetDialogView {
    pub(super) fn from_violation(
        violation: &BudgetViolation,
        status: &BudgetStatus,
        currency_symbol: &str,
        spending_limit: f64,
    ) -> Self {
        let (mode, title, explanation, missing_pricing, model_name) = match violation {
            BudgetViolation::LimitReached { .. } => (
                "exhausted",
                "Spending limit reached",
                "Estimated spending has reached the configured global limit, so AI processing is paused before the next turn. Raise the spending limit or reset the estimated expenditure to renew the budget. Actual provider charges may differ from these estimates.".to_owned(),
                Vec::new(),
                String::new(),
            ),
            BudgetViolation::MissingPricing { model_name, missing } => (
                "pricing",
                "Model pricing required",
                "Budget enforcement requires pricing for the selected model so estimated spending can be tracked reliably. Add the missing prices to this model profile, or disable budget enforcement. Processing remains paused until you resume it.".to_owned(),
                missing.clone(),
                model_name.clone(),
            ),
            BudgetViolation::Storage(error) => (
                "storage",
                "Spending storage unavailable",
                format!("Cumulative estimated spending could not be read or written reliably, so budget enforcement cannot continue safely. {error} You can reset the estimated expenditure below or disable budget enforcement. Processing remains paused until you resume it."),
                Vec::new(),
                String::new(),
            ),
        };
        let saved_expenditure = format_amount(status.expenditure);
        let saved_spending_limit = format_amount(spending_limit);
        let safeguard = matches!(mode, "exhausted" | "storage").then(|| {
            BudgetSafeguardView::dialog(
                true,
                saved_spending_limit.clone(),
                saved_expenditure.clone(),
                currency_symbol,
            )
        });
        Self {
            mode,
            title,
            explanation,
            safeguard,
            saved_expenditure,
            saved_spending_limit,
            missing_pricing,
            model_name,
            show_open_models: mode == "pricing",
            show_disable_enforcement: mode != "exhausted",
            error: String::new(),
            status: String::new(),
        }
    }

    pub(super) fn with_error(mut self, error: String) -> Self {
        self.error = error;
        self.status.clear();
        self
    }

    pub(super) fn with_inputs(mut self, expenditure: &str, spending_limit: &str) -> Self {
        if let Some(safeguard) = &mut self.safeguard {
            safeguard.expenditure = expenditure.to_owned();
            safeguard.spending_limit = spending_limit.to_owned();
        }
        self
    }

    pub(super) fn with_saved(mut self, expenditure: f64, spending_limit: f64) -> Self {
        self.saved_expenditure = format_amount(expenditure);
        self.saved_spending_limit = format_amount(spending_limit);
        if let Some(safeguard) = &mut self.safeguard {
            safeguard.expenditure = self.saved_expenditure.clone();
            safeguard.spending_limit = self.saved_spending_limit.clone();
        }
        self.error.clear();
        self.status =
            "Saved. Companion remains paused until you resume AI processing or submit a new prompt."
                .to_owned();
        self
    }

    pub(super) fn with_disabled(mut self) -> Self {
        self.mode = "disabled";
        self.title = "Budget enforcement disabled";
        self.explanation =
            "Budget enforcement is now disabled. Companion remains paused until you resume AI processing or submit a new prompt."
                .to_owned();
        self.safeguard = None;
        self.show_open_models = false;
        self.show_disable_enforcement = false;
        self.error.clear();
        self.status.clear();
        self
    }
}

/// One file the installation dialog names, so the user can see what would be
/// written before agreeing to it.
struct InstallFileView {
    path: String,
    /// The classification, already reduced to a short phrase. A file that
    /// somebody else changed is marked here rather than flagged separately,
    /// because the phrase is what tells the user why the file is listed.
    label: &'static str,
}

/// The single action the dialog offers for the current installation state.
///
/// The key travels back to the server, which re-derives the state from a fresh
/// examination rather than trusting it; the label is for display only.
struct InstallActionView {
    key: &'static str,
    label: &'static str,
}

/// Everything the installation dialog shows.
///
/// The wording for a state comes from [`InstallState`](crate::lua_install::InstallState)
/// rather than being
/// restated here, so the dialog and the notice that follows an installation all
/// describe the same state with the same words.
pub(super) struct InstallDialogView {
    /// A stable identifier for the state, for the stylesheet and the scripts.
    state_key: &'static str,
    /// The dialog heading, which is also its accessible name.
    title: &'static str,
    /// A sentence or two describing the state and what it means for the user.
    explanation: String,
    /// How the installed scripts compare with this build, counted rather than
    /// named. Empty when no examination has produced counts yet.
    summary: String,
    /// The action to carry out, absent when the state calls for none.
    action: Option<InstallActionView>,
    /// The files that are not already correct.
    files: Vec<InstallFileView>,
    /// Files a previous installation recorded that this build no longer ships.
    obsolete: Vec<String>,
    /// Extra detail about the running bridge when it is not compatible with this
    /// build. The files on disk and the scripts the game is running are
    /// independent, so this can be interesting even when everything matches.
    bridge_detail: Option<String>,
    /// The bridge's own status, in the same words the logs use.
    bridge_label: &'static str,
    /// Whether the user must acknowledge replacing modified files.
    requires_confirmation: bool,
    /// Whether the Details overlay is offered. A pending restart already
    /// explains itself and has no install decision to inform, so the button
    /// would only open a panel repeating that the bridge is not loaded.
    show_details: bool,
    /// Whether the dialog should present itself without being asked.
    open: bool,
    /// Whether a check or an installation is currently running.
    busy: bool,
    /// The version of the embedded scripts this build would install.
    version: String,
    /// The mod directory an installation would write to, once it is known.
    target: Option<String>,
}

impl InstallDialogView {
    pub(super) fn from_status(status: &InstallStatus) -> Self {
        Self {
            state_key: status.state.key(),
            title: status.state.label(),
            explanation: status.state.explanation(),
            summary: install_summary(status.counts),
            action: status.state.action().map(|action| InstallActionView {
                key: action.key(),
                label: action.label(),
            }),
            files: status
                .files
                .iter()
                .map(|file| InstallFileView {
                    path: file.path.clone(),
                    label: file.label,
                })
                .collect(),
            obsolete: status.obsolete.clone(),
            bridge_detail: status.bridge_detail.clone(),
            bridge_label: status.bridge.label(),
            requires_confirmation: status.requires_confirmation(),
            show_details: !matches!(status.state, InstallState::RestartRequired { .. }),
            open: status.prompt,
            busy: status.busy,
            version: status.version.clone(),
            target: status.target.clone(),
        }
    }
}

/// A one-line count of how the installed scripts compare with this build.
///
/// Which files are involved is the details panel's job; a user deciding whether
/// to act needs to know how much is at stake, not which file is which. Modified
/// and unknown-provenance files are combined because both mean "changed since
/// DFCompanion installed them", which is the point the confirmation gate makes.
/// An empty string means no examination has produced counts, or the trees are
/// empty, so there is nothing to count.
fn install_summary(counts: Option<InstallCounts>) -> String {
    let Some(counts) = counts.filter(|counts| counts.total() > 0) else {
        return String::new();
    };
    let mut parts = Vec::new();
    if counts.current > 0 {
        parts.push(format!("{} up to date", counts.current));
    }
    if counts.outdated > 0 {
        parts.push(format!("{} out of date", counts.outdated));
    }
    if counts.missing > 0 {
        parts.push(format!("{} missing", counts.missing));
    }
    let changed = counts.modified + counts.unknown;
    if changed > 0 {
        parts.push(format!(
            "{changed} changed since DFCompanion installed them"
        ));
    }
    format!(
        "{} managed script files: {}.",
        counts.total(),
        parts.join(", ")
    )
}

/// The label the header pill should show instead of the game's state, if any.
///
/// The pill reports the installation rather than the game while the
/// installation needs attention: there is no point naming a fortress when the
/// scripts this app uses are not the ones this build expects. Only a reachable
/// DFHack with an actionable installation qualifies. A read-only instance is
/// reported like any other: it cannot act on the news, but it is still the
/// honest answer to "what is this game running?". Closing the dialog does not
/// clear this; Settings > "Check mod health…" brings the dialog back.
///
/// A pending restart gets its own wording so a successful install does not keep
/// telling the user that an update or install is still needed.
pub(super) fn mod_pill_label(status: &InstallStatus) -> Option<&'static str> {
    if !(status.reachable && status.is_visible() && status.state.is_actionable()) {
        return None;
    }
    Some(match status.state {
        InstallState::RestartRequired { .. } => "Restart Dwarf Fortress",
        _ => "DFCompanion mod needs update/install",
    })
}

/// The install-related views for one installation status, or nothing when an
/// unknown connection means there is nothing worth saying at all.
///
/// A read-only instance still yields a value here, because its header reports
/// the installation state; only its `dialog` is absent.
pub(super) struct InstallViews {
    /// The dialog's content, or nothing when this instance must not offer to
    /// write scripts. The dialog is the only part of the install UI that acts,
    /// so withholding it is what makes a read-only instance harmless.
    pub(super) dialog: Option<InstallDialogView>,
    /// See [`mod_pill_label`], evaluated here so both the page and the UI event
    /// stream read the label from one place.
    pub(super) mod_pill_label: Option<&'static str>,
}

impl InstallViews {
    pub(super) fn new(status: &InstallStatus) -> Option<Self> {
        status.is_visible().then(|| Self {
            dialog: (!status.read_only).then(|| InstallDialogView::from_status(status)),
            mod_pill_label: mod_pill_label(status),
        })
    }
}

#[derive(Template)]
#[template(path = "index.html")]
struct IndexTemplate<'a> {
    theme: &'static str,
    configurations: &'a [ConfigurationListItem],
    active_id: Option<&'a str>,
    chat_state_message: &'static str,
    chat_state_blocked: bool,
    chat_paused: bool,
    persona: PersonaSelectorView<'a>,
    lifecycle: LifecycleStateView,
    estimated_cost: EstimatedCostView,
    budget_dialog: Option<BudgetDialogView>,
    install_dialog: Option<InstallDialogView>,
    oob: bool,
    value: &'a str,
    chat_autofocus: bool,
    notification_history_limit: usize,
}

#[derive(Template)]
#[template(path = "global-settings.html")]
struct GlobalSettingsTemplate<'a> {
    configurations: &'a [ConfigurationListItem],
    active_id: Option<&'a str>,
    personas: &'a [PersonaSummary],
    persona_id: &'a str,
    currency: CurrencySettingView,
    budget: BudgetSafeguardView,
    error: &'a str,
}

#[derive(Template)]
#[template(path = "budget-dialog-content.html")]
struct BudgetDialogTemplate<'a> {
    view: &'a BudgetDialogView,
}

#[derive(Template)]
#[template(path = "budget-warning-content.html")]
struct BudgetWarningTemplate {}

pub(super) fn render_budget_dialog(view: &BudgetDialogView) -> Result<String, RenderError> {
    Ok(BudgetDialogTemplate { view }.render()?)
}

pub(super) fn render_budget_warning() -> Result<String, RenderError> {
    Ok(BudgetWarningTemplate {}.render()?)
}

#[derive(Template)]
#[template(path = "install-dialog-content.html")]
struct InstallDialogTemplate<'a> {
    view: &'a InstallDialogView,
}

pub(super) fn render_install_dialog(view: &InstallDialogView) -> Result<String, RenderError> {
    Ok(InstallDialogTemplate { view }.render()?)
}

#[derive(Template)]
#[template(path = "checkin-control.html")]
struct CheckinControlTemplate<'a> {
    session_id: &'a str,
    enabled: bool,
    event_enabled: bool,
    available: bool,
}

#[derive(Template)]
#[template(path = "fortress-settings.html")]
struct FortressSettingsTemplate<'a> {
    session_id: &'a str,
    personas: &'a [PersonaSummary],
    selected_id: &'a str,
    global_name: String,
    missing: bool,
    enabled: bool,
    event_enabled: bool,
}

pub(super) fn render_fortress_settings(
    personas: &[PersonaSummary],
    global_id: Option<&str>,
    lifecycle: &LifecycleStatus,
    settings: &crate::app::ActiveCheckinSettings,
) -> Result<String, RenderError> {
    let persona = PersonaSelectorView::new(personas, global_id, lifecycle, "");
    Ok(FortressSettingsTemplate {
        session_id: &settings.session_id,
        personas,
        selected_id: persona.selected_id,
        global_name: persona.global_name,
        missing: !persona.selected_id.is_empty()
            && !personas.iter().any(|item| item.id == persona.selected_id),
        enabled: settings.settings.interval.is_some(),
        event_enabled: settings.settings.event_turns,
    }
    .render()?)
}

#[derive(Template)]
#[template(path = "fortress-settings-unavailable.html")]
struct FortressSettingsUnavailableTemplate {}

/// The Fortress settings panel rendered when it cannot currently be edited
/// (no fortress or an outdated plugin), so the dialog never sits at
/// "Loading..." with nothing to display.
pub(super) fn render_fortress_settings_unavailable() -> Result<String, RenderError> {
    Ok(FortressSettingsUnavailableTemplate {}.render()?)
}

pub(super) fn render_checkin_control(
    settings: Option<&crate::app::ActiveCheckinSettings>,
) -> Result<String, RenderError> {
    Ok(CheckinControlTemplate {
        session_id: settings.map_or("", |active| active.session_id.as_str()),
        enabled: settings.is_some_and(|active| active.settings.interval.is_some()),
        event_enabled: settings.is_some_and(|active| active.settings.event_turns),
        available: settings.is_some(),
    }
    .render()?)
}

struct PersonaSelectorView<'a> {
    selected_id: &'a str,
    fortress_loaded: bool,
    label: String,
    global_name: String,
    error: &'a str,
}

impl<'a> PersonaSelectorView<'a> {
    fn new(
        personas: &'a [PersonaSummary],
        global_id: Option<&str>,
        lifecycle: &'a LifecycleStatus,
        error: &'a str,
    ) -> Self {
        let global_name = global_id
            .and_then(|id| personas.iter().find(|persona| persona.id == id))
            .map_or_else(
                || "none selected".to_owned(),
                |persona| persona.display_name().into_owned(),
            );
        let fortress_loaded = lifecycle.state == LifecycleState::MapLoaded;
        let selected_id = lifecycle.fortress_persona_id.as_deref().unwrap_or("");
        let label = if !fortress_loaded {
            "fortress not loaded".to_owned()
        } else if selected_id.is_empty() {
            format!("{global_name} (global)")
        } else {
            personas
                .iter()
                .find(|persona| persona.id == selected_id)
                .map_or_else(
                    || "unavailable".to_owned(),
                    |persona| persona.display_name().into_owned(),
                )
        };
        Self {
            selected_id,
            fortress_loaded,
            label,
            global_name,
            error,
        }
    }
}

#[derive(Template)]
#[template(path = "persona-selector.html")]
struct PersonaSelectorTemplate<'a> {
    persona: PersonaSelectorView<'a>,
}

#[derive(Template)]
#[template(path = "settings.html")]
struct SettingsPageTemplate {
    theme: &'static str,
}

pub(super) fn render_settings_page(theme: Theme) -> Result<String, RenderError> {
    Ok(SettingsPageTemplate { theme: theme.key() }.render()?)
}

#[derive(Template)]
#[template(path = "chat-actions.html")]
struct ChatActionsTemplate {
    chat_paused: bool,
    chat_state_blocked: bool,
}

#[derive(Template)]
#[template(path = "chat-state-content.html")]
struct ChatStateContentTemplate {
    chat_state_message: &'static str,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LifecycleStateView {
    state_class: &'static str,
    label: String,
    detail: Option<String>,
    accessible_description: String,
    session_id: String,
}

impl LifecycleStateView {
    /// Builds the header pill. `mod_pill` replaces the game's own state with
    /// the installation's: see [`mod_pill_label`] for when that happens.
    fn new(status: &LifecycleStatus, mod_pill: Option<&'static str>) -> Self {
        let retained = status.fortress_name.as_deref().map(str::trim);
        let (state_class, label, detail) = if let Some(label) = mod_pill {
            (
                "mod-unavailable",
                label,
                retained
                    .filter(|name| !name.is_empty())
                    .map(|name| format!("Last fortress: {name}")),
            )
        } else {
            match status.state {
                LifecycleState::Unreachable => (
                    "unreachable",
                    "DFHack unavailable",
                    retained
                        .filter(|name| !name.is_empty())
                        .map(|name| format!("Last fortress: {name}")),
                ),
                LifecycleState::Initialized => (
                    "initialized",
                    "DFHack connected",
                    Some(match retained {
                        Some(name) if !name.is_empty() => {
                            format!("No world loaded · last fortress: {name}")
                        }
                        _ => "No world loaded".to_owned(),
                    }),
                ),
                LifecycleState::WorldLoaded => (
                    "world-loaded",
                    "World loaded",
                    Some(match retained {
                        Some(name) if !name.is_empty() => {
                            format!("No fortress loaded · last: {name}")
                        }
                        _ => "No fortress loaded".to_owned(),
                    }),
                ),
                LifecycleState::MapLoaded => (
                    "map-loaded",
                    "Fortress loaded",
                    retained.filter(|name| !name.is_empty()).map(str::to_owned),
                ),
            }
        };
        let accessible_description = match &detail {
            Some(detail) => format!("{label}. {detail}"),
            None => label.to_owned(),
        };
        Self {
            state_class,
            label: label.to_owned(),
            detail,
            accessible_description,
            session_id: if mod_pill.is_none() && status.state == LifecycleState::MapLoaded {
                status.session_id.clone().unwrap_or_default()
            } else {
                String::new()
            },
        }
    }
}

#[derive(Template)]
#[template(path = "lifecycle-state-content.html")]
struct LifecycleStateContentTemplate {
    lifecycle: LifecycleStateView,
}

#[derive(Template)]
#[template(path = "navigation-models.html")]
struct NavigationModelsTemplate<'a> {
    configurations: &'a [ConfigurationListItem],
    active_id: Option<&'a str>,
    error: &'a str,
}

#[derive(Template)]
#[template(path = "navigation-fortress-personas.html")]
struct NavigationFortressPersonasTemplate<'a> {
    personas: &'a [PersonaSummary],
    selected_id: &'a str,
    global_name: &'a str,
    session_id: &'a str,
    error: &'a str,
}

#[derive(Template)]
#[template(path = "active-configuration.html")]
struct ActiveConfigurationTemplate<'a> {
    configurations: &'a [ConfigurationListItem],
    active_id: Option<&'a str>,
    oob: bool,
}

pub fn render_notification(
    id: u64,
    message: &DisplayMessage,
    rollback_eligible: bool,
) -> Result<String, RenderError> {
    render_notification_with_swap(id, message, rollback_eligible, false)
}

/// Renders a replacement notification card that swaps into the existing card
/// with the same id.
pub fn render_notification_update(
    id: u64,
    message: &DisplayMessage,
    rollback_eligible: bool,
) -> Result<String, RenderError> {
    render_notification_with_swap(id, message, rollback_eligible, true)
}

fn render_notification_with_swap(
    id: u64,
    message: &DisplayMessage,
    rollback_eligible: bool,
    oob: bool,
) -> Result<String, RenderError> {
    let is_automatic = message.kind() == DisplayMessageKind::Automatic;
    let is_markdown = message.kind().is_markdown();
    let explicit_text = message.explicit_text();
    let body = if is_automatic {
        message.automatic_prefix().trim().to_owned()
    } else if is_markdown {
        markdown_to_safe_html(explicit_text)
    } else {
        explicit_text.to_owned()
    };
    let automatic_prefix = if is_automatic {
        None
    } else {
        let trimmed = message.automatic_prefix().trim();
        (!trimmed.is_empty()).then_some(trimmed)
    };
    let automatic_suffix = if is_automatic {
        None
    } else {
        let trimmed = message.automatic_suffix().trim();
        (!trimmed.is_empty()).then_some(trimmed)
    };
    Ok(NotificationTemplate {
        id,
        kind: message.kind().key(),
        label: message.kind().label(),
        body: &body,
        markdown: is_markdown,
        automatic_prefix,
        automatic_suffix,
        input_state: message.input_state().map(|state| state.key()),
        rollback_eligible,
        oob,
    }
    .render()?
    .trim()
    .to_owned())
}

/// Renders the out-of-band state-badge swap for an input-state change.
pub fn render_notification_state(id: u64, state: InputState) -> Result<String, RenderError> {
    Ok(NotificationStateTemplate {
        id,
        input_state: state.key(),
    }
    .render()?
    .trim()
    .to_owned())
}

#[derive(Template)]
#[template(path = "help-about-content.html")]
struct HelpAboutContentTemplate<'a> {
    version: &'a str,
    script_version: &'a str,
}

/// Renders the About dialog body, loaded from the Help menu.
pub fn render_about_content(script_version: &str) -> Result<String, RenderError> {
    Ok(HelpAboutContentTemplate {
        version: env!("CARGO_PKG_VERSION"),
        script_version,
    }
    .render()?)
}

#[derive(Template)]
#[template(path = "licenses.html")]
struct LicensesPageTemplate {
    notices_html: String,
    theme: &'static str,
}

pub fn render_licenses_page(theme: Theme) -> Result<String, RenderError> {
    Ok(LicensesPageTemplate {
        notices_html: markdown_to_safe_html(include_str!("../../NOTICE.md")),
        theme: theme.key(),
    }
    .render()?)
}

/// Companion and player text is untrusted Markdown (model output, game
/// names), so it is always sanitized: links open safely, and images and
/// styling are dropped.
fn markdown_to_safe_html(markdown: &str) -> String {
    use pulldown_cmark::{html, Event, Options, Parser};

    let options =
        Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS;
    let parser = Parser::new_ext(markdown, options).map(|event| match event {
        Event::SoftBreak => Event::HardBreak,
        event => event,
    });
    let mut unsafe_html = String::new();
    html::push_html(&mut unsafe_html, parser);

    ammonia::Builder::default()
        .rm_tags(&["img", "style"])
        .link_rel(Some("noopener noreferrer"))
        .set_tag_attribute_value("a", "target", "_blank")
        .clean(&unsafe_html)
        .to_string()
}

/// The chat status line, plus an out-of-band replacement that empties the
/// message box (setting `value` is the only way to clear what was typed).
pub fn render_chat_sent() -> Result<String, RenderError> {
    Ok(ChatSentTemplate {
        oob: true,
        value: "",
        chat_autofocus: false,
    }
    .render()?)
}

/// The status line for a rollback, plus an out-of-band replacement of the
/// message box with the combined dropped text and whatever was already typed.
pub fn render_rollback_reply(value: &str) -> Result<String, RenderError> {
    Ok(RollbackReplyTemplate {
        oob: true,
        value,
        chat_autofocus: false,
    }
    .render()?)
}

/// Renders the main page with the configuration selector already in place.
#[allow(clippy::too_many_arguments)]
pub fn render_index(
    configurations: &[ConfigurationListItem],
    active_id: Option<&str>,
    chat_state: ChatState,
    lifecycle: &LifecycleStatus,
    personas: &[PersonaSummary],
    global_persona_id: Option<&str>,
    (chat_autofocus, theme, estimated_cost): (bool, Theme, EstimatedCostView),
    budget_dialog: Option<BudgetDialogView>,
    install: Option<InstallViews>,
) -> Result<String, RenderError> {
    let chat_state_message = chat_state_text(chat_state);
    let (install_dialog, mod_pill) = match install {
        Some(views) => (views.dialog, views.mod_pill_label),
        None => (None, None),
    };
    Ok(IndexTemplate {
        theme: theme.key(),
        configurations,
        active_id,
        notification_history_limit: NOTIFICATION_HISTORY_LIMIT,
        chat_state_message,
        chat_state_blocked: chat_state == ChatState::Blocked,
        chat_paused: chat_state == ChatState::Paused,
        persona: PersonaSelectorView::new(personas, global_persona_id, lifecycle, ""),
        lifecycle: LifecycleStateView::new(lifecycle, mod_pill),
        estimated_cost,
        budget_dialog,
        install_dialog,
        oob: false,
        value: "",
        chat_autofocus,
    }
    .render()?)
}

pub(super) fn render_global_settings(
    configurations: &[ConfigurationListItem],
    active_id: Option<&str>,
    personas: &[PersonaSummary],
    persona_id: &str,
    currency_symbol: &str,
    budget: BudgetSafeguardView,
    error: &str,
) -> Result<String, RenderError> {
    Ok(GlobalSettingsTemplate {
        configurations,
        active_id,
        personas,
        persona_id,
        currency: CurrencySettingView::new(currency_symbol),
        budget,
        error,
    }
    .render()?)
}

pub fn render_persona_selector(
    personas: &[PersonaSummary],
    global_id: Option<&str>,
    lifecycle: &LifecycleStatus,
    error: &str,
) -> Result<String, RenderError> {
    Ok(PersonaSelectorTemplate {
        persona: PersonaSelectorView::new(personas, global_id, lifecycle, error),
    }
    .render()?
    .replace('\r', ""))
}

pub fn render_chat_actions(state: ChatState) -> Result<String, RenderError> {
    Ok(ChatActionsTemplate {
        chat_paused: state == ChatState::Paused,
        chat_state_blocked: state == ChatState::Blocked,
    }
    .render()?
    .replace('\r', ""))
}

pub fn render_lifecycle_state_content(
    lifecycle: &LifecycleStatus,
    mod_pill: Option<&'static str>,
) -> Result<String, RenderError> {
    Ok(LifecycleStateContentTemplate {
        lifecycle: LifecycleStateView::new(lifecycle, mod_pill),
    }
    .render()?
    .replace('\r', ""))
}

pub fn render_chat_state_content(chat_state: ChatState) -> Result<String, RenderError> {
    Ok(ChatStateContentTemplate {
        chat_state_message: chat_state_text(chat_state),
    }
    .render()?
    .replace('\r', ""))
}

fn chat_state_text(chat_state: ChatState) -> &'static str {
    match chat_state {
        ChatState::Idle => "Running",
        ChatState::Processing => "Waiting for AI response",
        ChatState::Blocked => "Blocked",
        ChatState::Paused => "Paused",
    }
}

fn provider_preset_options(presets: &[ProviderPreset]) -> Vec<ProviderPresetOption> {
    presets
        .iter()
        .map(|preset| ProviderPresetOption {
            name: preset.name.clone(),
        })
        .collect()
}

pub(super) fn render_navigation_models(
    configurations: &[ConfigurationListItem],
    active_id: Option<&str>,
    error: &str,
) -> Result<String, RenderError> {
    Ok(NavigationModelsTemplate {
        configurations,
        active_id,
        error,
    }
    .render()?)
}

pub(super) fn render_navigation_fortress_personas(
    personas: &[PersonaSummary],
    global_id: Option<&str>,
    lifecycle: &LifecycleStatus,
    error: &str,
) -> Result<String, RenderError> {
    let persona = PersonaSelectorView::new(personas, global_id, lifecycle, error);
    Ok(NavigationFortressPersonasTemplate {
        personas,
        selected_id: persona.selected_id,
        global_name: &persona.global_name,
        session_id: lifecycle.session_id.as_deref().unwrap_or(""),
        error,
    }
    .render()?)
}

/// Renders the active-configuration selector. With `oob` set, the fragment is
/// marked to replace the selector already on the page.
pub fn render_active_configuration(
    configurations: &[ConfigurationListItem],
    active_id: Option<&str>,
    oob: bool,
) -> Result<String, RenderError> {
    Ok(ActiveConfigurationTemplate {
        configurations,
        active_id,
        oob,
    }
    .render()?)
}

pub fn render_model_discovery_result(
    id: &str,
    models: &[String],
    error: &str,
) -> Result<String, RenderError> {
    let status = if !error.is_empty() {
        error.to_owned()
    } else if models.is_empty() {
        "The provider returned no model IDs. Manual entry is still available.".to_owned()
    } else {
        format!(
            "Loaded {} model suggestion{}.",
            models.len(),
            if models.len() == 1 { "" } else { "s" }
        )
    };
    Ok(ModelDiscoveryResultTemplate {
        id,
        models,
        status: &status,
        failed: !error.is_empty(),
    }
    .render()?)
}

#[cfg(test)]
mod test {
    use crate::app::install::InstallFileLine;
    use crate::lua_bridge::BridgeCompatibility;
    use crate::lua_install::InstallState;
    use crate::notifications::DisplayMessageKind;

    use super::*;

    /// One writable-instance status with a modified file, an obsolete file, and
    /// the dialog prompt under the caller's control.
    fn install_status(state: InstallState, prompt: bool, busy: bool) -> InstallStatus {
        InstallStatus {
            state,
            bridge: BridgeCompatibility::Compatible,
            reachable: true,
            version: "0.1.0".to_string(),
            target: Some("C:/Dwarf Fortress/mods/dfcompanion".to_string()),
            counts: None,
            files: vec![InstallFileLine {
                path: "internal/dfcompanion/creatures.lua".to_string(),
                label: "changed since installation",
                needs_confirmation: true,
            }],
            obsolete: vec!["internal/dfcompanion/old.lua".to_string()],
            problem: None,
            bridge_detail: None,
            prompt,
            busy,
            read_only: false,
        }
    }

    /// The pill takes over the header whenever the installation itself needs
    /// attention, so the predicate has to cover every actionable state and
    /// nothing else. A state the dialog would not volunteer must leave the
    /// game's own state on screen.
    #[test]
    fn mod_unavailable_should_report_only_actionable_installations() {
        let actionable = [
            InstallState::NotInstalled,
            InstallState::UpdateAvailable,
            InstallState::RepairNeeded,
            InstallState::Modified,
            InstallState::Failed {
                message: "DFHack refused the copy".to_owned(),
            },
            InstallState::RestartRequired {
                message: "restart DFHack".to_owned(),
            },
        ];
        for state in actionable {
            let status = install_status(state.clone(), false, false);
            assert!(
                mod_pill_label(&status).is_some(),
                "{state:?} needs the user, so the pill should report the mod"
            );
        }

        let quiet = [
            InstallState::Current,
            InstallState::Unknown,
            InstallState::Installing,
            InstallState::Unavailable,
        ];
        for state in quiet {
            let status = install_status(state.clone(), false, false);
            assert!(
                mod_pill_label(&status).is_none(),
                "{state:?} must not displace the game's own state"
            );
        }

        let mut unreachable = install_status(InstallState::NotInstalled, false, false);
        unreachable.reachable = false;
        assert!(
            mod_pill_label(&unreachable).is_none(),
            "with no DFHack there is nothing to install, so the game's state stands"
        );

        let mut read_only = install_status(InstallState::UpdateAvailable, false, false);
        read_only.read_only = true;
        assert!(
            mod_pill_label(&read_only).is_some(),
            "a read-only instance still reports an installation it cannot act on"
        );

        let restarting = install_status(
            InstallState::RestartRequired {
                message: "restart DF".to_owned(),
            },
            false,
            false,
        );
        assert_eq!(
            mod_pill_label(&restarting),
            Some("Restart Dwarf Fortress"),
            "a completed install waiting for a restart must not still say update/install"
        );
    }

    /// A read-only instance reports the installation in its header but is never
    /// handed the dialog: the dialog is the only part of the install UI that
    /// acts, so withholding it is what makes such an instance harmless.
    #[test]
    fn install_views_should_withhold_the_dialog_from_read_only_instances() {
        let mut status = install_status(InstallState::UpdateAvailable, false, false);
        status.read_only = true;

        let views = InstallViews::new(&status).expect("the header still has something to say");

        assert!(
            views.dialog.is_none(),
            "a read-only instance cannot install anything"
        );
        assert!(
            views.mod_pill_label.is_some(),
            "the header still reports the installation"
        );
    }

    /// Focus has to land inside an open modal, and the dialog needs a
    /// description so the modal announcement says what the state means.
    #[test]
    fn install_dialog_should_render_a_focusable_status_and_a_description() {
        let views = InstallViews::new(&install_status(InstallState::UpdateAvailable, true, true))
            .expect("a writable instance should show the dialog");
        let rendered = render_install_dialog(
            views
                .dialog
                .as_ref()
                .expect("a writable instance offers the dialog"),
        )
        .unwrap();

        assert!(
            rendered.contains(
                "<p class=\"install-dialog-status\" role=\"status\" tabindex=\"-1\">Working…</p>"
            ),
            "{rendered}"
        );
        assert!(
            rendered.contains("<h2 id=\"install-dialog-title\" tabindex=\"-1\">"),
            "{rendered}"
        );
        assert!(
            rendered.contains("<p id=\"install-dialog-explanation\">"),
            "{rendered}"
        );
    }

    /// The prompt has to describe the installation as a whole. A user deciding
    /// whether to act needs to know how much is at stake; naming individual
    /// files in the prompt buries that in noise, so the paths belong to the
    /// details panel alone.
    #[test]
    fn install_dialog_should_summarise_counts_without_naming_files() {
        let mut status = install_status(InstallState::Modified, true, false);
        status.counts = Some(InstallCounts {
            current: 12,
            missing: 1,
            modified: 1,
            unknown: 1,
            ..InstallCounts::default()
        });
        let views = InstallViews::new(&status).expect("a writable instance should show the dialog");
        let rendered = render_install_dialog(
            views
                .dialog
                .as_ref()
                .expect("a writable instance offers the dialog"),
        )
        .unwrap();
        let (prompt, details) = rendered
            .split_once("<dialog id=\"install-dialog-details\"")
            .expect("the details panel is always rendered");

        assert!(
            prompt.contains(
                "<p class=\"install-dialog-summary\">15 managed script files: 12 up to date, 1 missing, 2 changed since DFCompanion installed them.</p>"
            ),
            "{prompt}"
        );
        assert!(
            !prompt.contains("creatures.lua") && !prompt.contains("old.lua"),
            "the prompt must not name files: {prompt}"
        );
        assert!(
            !prompt.contains("C:/Dwarf Fortress/mods/dfcompanion"),
            "the install target belongs to the details panel: {prompt}"
        );
        assert!(
            details.contains("<code>internal/dfcompanion/creatures.lua</code>"),
            "{details}"
        );
        assert!(
            details.contains("<code>internal/dfcompanion/old.lua</code>"),
            "{details}"
        );
        assert!(
            details.contains("<code>C:/Dwarf Fortress/mods/dfcompanion</code>"),
            "{details}"
        );
    }

    /// The two branches a user actually has to tell apart: an update that can
    /// proceed, and an update that would discard local edits.
    #[test]
    fn install_summary_should_distinguish_updates_from_modified_files() {
        let cases = [
            (
                InstallCounts {
                    current: 13,
                    outdated: 2,
                    ..InstallCounts::default()
                },
                "15 managed script files: 13 up to date, 2 out of date.",
            ),
            (
                InstallCounts {
                    current: 15,
                    ..InstallCounts::default()
                },
                "15 managed script files: 15 up to date.",
            ),
        ];
        for (counts, expected) in cases {
            assert_eq!(install_summary(Some(counts)), expected);
        }
    }

    /// Nothing to count means no summary line, rather than a puzzling
    /// "0 managed script files".
    #[test]
    fn install_summary_should_be_empty_without_counts() {
        assert_eq!(install_summary(None), "");
        assert_eq!(install_summary(Some(InstallCounts::default())), "");
    }

    /// The details panel is a second modal layer, so it needs its own heading
    /// and its own way out; the prompt must keep exactly one submit button for
    /// the action, with the details trigger outside that role.
    #[test]
    fn install_dialog_should_separate_the_details_panel_from_the_prompt() {
        let views =
            InstallViews::new(&install_status(InstallState::Modified, true, false)).unwrap();
        let rendered = render_install_dialog(
            views
                .dialog
                .as_ref()
                .expect("a writable instance offers the dialog"),
        )
        .unwrap();

        assert!(
            rendered.contains(
                "<dialog id=\"install-dialog-details\" class=\"install-dialog install-dialog-details\" aria-labelledby=\"install-dialog-details-title\">"
            ),
            "{rendered}"
        );
        assert!(
            rendered.contains("<h2 id=\"install-dialog-details-title\" tabindex=\"-1\">"),
            "{rendered}"
        );
        assert!(
            rendered
                .contains("<button type=\"button\" data-install-details-open>Details…</button>"),
            "{rendered}"
        );
        assert!(
            rendered.contains("<button type=\"button\" data-install-details-close>Close</button>"),
            "{rendered}"
        );
        assert_eq!(
            rendered.matches("type=\"submit\"").count(),
            1,
            "the prompt drives its action from a single submit button: {rendered}"
        );
        assert!(
            !rendered.contains("role=\"status\"") && !rendered.contains("role=\"alert\""),
            "the details panel must not compete with the prompt to be announced: {rendered}"
        );
    }

    #[test]
    fn install_dialog_should_hide_details_when_restart_is_all_that_is_needed() {
        let views = InstallViews::new(&install_status(
            InstallState::RestartRequired {
                message: "restart Dwarf Fortress".to_owned(),
            },
            true,
            false,
        ))
        .unwrap();
        let rendered = render_install_dialog(
            views
                .dialog
                .as_ref()
                .expect("a writable instance offers the dialog"),
        )
        .unwrap();

        assert!(
            !rendered.contains("data-install-details-open"),
            "a pending restart needs no Details button: {rendered}"
        );
    }

    #[test]
    fn should_render_the_current_fortress_checkin_setting() {
        let unavailable = render_checkin_control(None).unwrap();
        assert!(unavailable.contains("id=\"periodic-turns\" name=\"periodic_turns\" disabled"));
        let settings = crate::app::ActiveCheckinSettings {
            session_id: "abc-123".into(),
            settings: crate::game_state::CheckinSettings {
                interval: Some(2400),
                revision: 3,
                event_turns: false,
                event_revision: 0,
            },
        };
        let enabled = render_checkin_control(Some(&settings)).unwrap();
        assert!(enabled.contains("name=\"session_id\" value=\"abc-123\""));
        assert!(enabled.contains("name=\"periodic_turns\" checked"));
    }

    #[test]
    fn should_render_an_available_unchecked_control_when_checkins_are_disabled() {
        let settings = crate::app::ActiveCheckinSettings {
            session_id: "abc-123".into(),
            settings: crate::game_state::CheckinSettings {
                interval: None,
                revision: 3,
                event_turns: false,
                event_revision: 0,
            },
        };
        let html = render_checkin_control(Some(&settings)).unwrap();
        assert!(html.contains("id=\"periodic-turns\" name=\"periodic_turns\">"));
    }

    #[test]
    fn help_system_text_uses_automatic_text_styling_and_escapes_instructions() {
        let rendered =
            render_help_system_text("\nBuilt-in rules.\n\nUse <em>care</em> & be brief.\n")
                .expect("help fragment should render");

        assert!(rendered.contains("with every conversation request"));
        assert!(rendered.contains("<div class=\"notification-automatic help-dialog-block\">"));
        assert!(rendered.contains("<div class=\"notification-automatic-label\">System text</div>"));
        assert!(rendered.contains(
            "<pre class=\"notification-automatic-text\">Built-in rules.\n\nUse &#60;em&#62;care&#60;/em&#62; &#38; be brief.</pre>"
        ));
    }

    #[test]
    fn help_tool_descriptions_render_exposed_definitions_with_their_schemas() {
        let definitions = crate::ai_tools::definitions();
        let rendered =
            render_help_tool_descriptions(&definitions).expect("help fragment should render");

        assert!(rendered.contains("with every conversation request"));
        assert!(
            rendered.contains("<div class=\"notification-automatic-label\">list_work_orders</div>")
        );
        assert!(rendered.contains("tool_help"));
        assert!(rendered.contains("&#34;additionalProperties&#34;: false"));
        assert_eq!(
            rendered.matches("help-dialog-tool").count(),
            definitions.len()
        );
    }

    fn item(id: &str, name: &str, key_saved: bool) -> ConfigurationListItem {
        ConfigurationListItem {
            id: id.to_owned(),
            name: name.to_owned(),
            api_key_saved: key_saved,
        }
    }

    #[test]
    fn should_show_both_versions_when_rendering_the_about_dialog() {
        let rendered = render_about_content(crate::lua_dist::displayed_version()).unwrap();

        assert!(rendered.contains(env!("CARGO_PKG_VERSION")));
        assert!(!rendered.contains("unknown"));
        assert!(rendered.contains("/licenses"));
    }

    #[test]
    fn should_include_the_notices_when_rendering_the_licenses_page() {
        let rendered = render_licenses_page(Theme::Light).unwrap();

        assert!(rendered.contains("Third-party notices"));
        assert!(rendered.contains("Microsoft WebView2 loader"));
    }
    #[test]
    fn speech_is_rendered_as_markdown_with_a_label() {
        let rendered = render_notification(
            1,
            &DisplayMessage::new(DisplayMessageKind::Companion, "**Hello**\nthere"),
            false,
        )
        .expect("notification should render");

        assert!(rendered
            .starts_with("<div id=\"notif-1\" class=\"notification\" data-kind=\"companion\">"));
        assert!(rendered.contains("<strong class=\"notification-header\">Companion:</strong>"));
        assert!(rendered.contains("<strong>Hello</strong><br>"));
        assert!(rendered.contains("<div class=\"markdown-body\">"));
    }

    #[test]
    fn notification_updates_swap_in_place_and_group_automatic_text() {
        let message = DisplayMessage::new(
            DisplayMessageKind::User,
            "Player messages:\n\nquestion\n\nAutomatic context:\nReport",
        )
        .with_automatic_prefix_len("Player messages:\n\n".len())
        .with_automatic_suffix_len("\n\nAutomatic context:\nReport".len())
        .with_input_state(InputState::Pending);
        let rendered = render_notification_update(1, &message, true)
            .expect("updated notification should render");

        assert!(rendered.starts_with(
            "<div id=\"notif-1\" class=\"notification\" data-kind=\"user\" hx-swap-oob=\"true\">"
        ));
        assert!(rendered
            .contains("<div class=\"notification-automatic notification-automatic-prefix\">"));
        assert!(
            rendered.contains("<pre class=\"notification-automatic-text\">Player messages:</pre>")
        );
        assert!(rendered
            .contains("<div class=\"notification-automatic notification-automatic-suffix\">"));
        assert!(rendered.contains(
            "<pre class=\"notification-automatic-text\">Automatic context:\nReport</pre>"
        ));
        assert!(rendered.contains("question"));
        assert!(rendered.contains("data-input-state=\"pending\""));
        assert!(rendered.contains("rollback-form"));
    }

    #[test]
    fn automatic_prompt_cards_render_as_plaintext_cards_with_a_visible_header() {
        let rendered = render_notification(
            5,
            &DisplayMessage::automatic_prompt("\nNo player message. This is an automatic turn.\n"),
            false,
        )
        .expect("automatic prompt card should render");

        assert!(rendered
            .starts_with("<div id=\"notif-5\" class=\"notification\" data-kind=\"automatic\">"));
        assert!(
            rendered.contains("<strong class=\"notification-header\">Automatic prompt:</strong>")
        );
        assert!(rendered.contains(
            "<div class=\"plaintext-body\">No player message. This is an automatic turn.</div>"
        ));
        assert!(!rendered.contains("notification-automatic-text"));
        assert!(!rendered.contains("rollback-form"));
    }

    #[test]
    fn speech_categories_render_markdown_and_have_stable_kinds() {
        let rendered = render_notification(
            2,
            &DisplayMessage::new(DisplayMessageKind::User, "**Hello** & `code`\n- first"),
            false,
        )
        .expect("notification should render");

        assert!(rendered.contains("data-kind=\"user\""));
        assert!(rendered.contains("You:</strong>"));
        assert!(rendered.contains("<strong>Hello</strong>"));
        assert!(rendered.contains("<code>code</code>"));
        assert!(rendered.contains("<li>first</li>"));
        assert!(!rendered.contains("data-original-markdown"));
    }

    #[test]
    fn speech_markdown_is_sanitized() {
        let rendered = render_notification(
            3,
            &DisplayMessage::new(
                DisplayMessageKind::Companion,
                "<script>alert(1)</script>\n\n![x](http://e/x.png) [a](https://example.com) <img src=x onerror=alert(1)>[b](javascript:alert(1))",
            ),
            false,
        )
        .expect("notification should render");

        assert!(!rendered.contains("<script"));
        assert!(!rendered.contains("<img"));
        assert!(!rendered.contains("href=\"javascript:"));
        assert!(rendered.contains("href=\"https://example.com\""));
        assert!(rendered.contains("target=\"_blank\""));
        assert!(rendered.contains("noopener noreferrer"));
    }

    #[test]
    fn chat_sent_clears_the_message_box_out_of_band() {
        let rendered = render_chat_sent().expect("fragment should render");

        assert!(rendered.contains("Message queued."));
        assert!(rendered.contains("id=\"message\""));
        assert!(rendered.contains("hx-swap-oob=\"true\""));
        assert!(rendered.contains("aria-describedby=\"composer-hint\""));
        assert!(!rendered.contains("autofocus"));
    }

    #[test]
    fn should_escape_command_and_output_when_rendering_chat_help() {
        let rendered =
            render_chat_help("/tool <name>", "Result: <unknown>").expect("fragment should render");

        assert!(rendered.contains("/tool &#60;name&#62;"));
        assert!(rendered.contains("Result: &#60;unknown&#62;"));
        assert!(rendered.contains("Command output is below the chat."));
    }

    #[test]
    fn should_announce_when_command_output_is_cleared() {
        let rendered = render_chat_help_clear().expect("fragment should render");
        assert!(rendered.contains("Command output cleared."));
        assert!(!rendered.contains("below the chat"));
    }

    #[test]
    fn pages_include_their_fragments_without_load_requests() {
        let configurations = [ConfigurationListItem::from_configuration(
            &AiConfiguration {
                id: "one".to_owned(),
                name: "First".to_owned(),
                interaction_method: genai::adapter::AdapterKind::OpenAI,
                model_id: "m".to_owned(),
                url: "https://api.openai.com/v1/".to_owned(),
                persona_text: "s".to_owned(),
                context_window_tokens: crate::ai_config::DEFAULT_CONTEXT_WINDOW_TOKENS,
                max_output_tokens: crate::ai_config::DEFAULT_MAX_OUTPUT_TOKENS,
                reasoning_mode: ReasoningMode::Default,
                pricing: crate::ai_config::ModelPricing::default(),
            },
            true,
        )];

        let index = render_index(
            &configurations,
            Some("one"),
            ChatState::Idle,
            &LifecycleStatus::default(),
            &[],
            None,
            (
                true,
                Theme::Light,
                EstimatedCostView::new(
                    &BudgetStatus {
                        expenditure: 0.0,
                        loaded: true,
                        error: None,
                    },
                    false,
                    2.0,
                    "$",
                ),
            ),
            None,
            None,
        )
        .expect("index should render");
        assert!(index.contains("id=\"active-configuration\""));
        assert!(index.contains("<span class=\"chip-label\">Model: First</span>"));
        assert!(index.contains("htmx-config"));
        assert!(index.contains("name=\"message\""));
        assert!(index.contains("required autofocus"));
        assert!(index.contains(&format!(
            "<div id=\"notifications\" data-history-limit=\"{NOTIFICATION_HISTORY_LIMIT}\""
        )));
        assert!(!index.contains("<ol id=\"notifications\""));
        assert!(index.contains("id=\"copy-conversation\""));
        assert!(index.contains("Copy visible conversation as Markdown"));
        assert!(index.contains("id=\"copy-conversation-status\" role=\"status\""));
        assert!(index.contains("id=\"show-diagnostic\""));
        assert!(index.contains("id=\"show-tracing\""));
        assert!(index.contains("id=\"show-automatic\""));
        assert!(index.contains("Automatic prompt text"));
        assert!(index.contains("id=\"filter-automatic-help\""));
        assert!(index.contains("id=\"chat-state\""));
        assert!(index.contains("id=\"lifecycle-state\""));
        assert!(index.contains("data-lifecycle-state=\"unreachable\""));
        assert!(!index.contains("Waiting for AI response"));
        assert!(!index.contains("hx-trigger=\"load\"\n           hx-swap"));
        assert!(!index.contains("hx-swap-oob"));
        assert!(index.contains("Est. cost:"));
        assert!(index.contains("$0.000"));
        assert!(index.contains("id=\"estimated-cost\""));
        assert!(index.contains("popovertarget=\"estimated-cost-help\""));
        assert!(index.contains("aria-describedby=\"estimated-cost-help\""));
        assert!(index.contains("id=\"estimated-cost-help\""));
        let document = scraper::Html::parse_document(&index);
        let count = |selector: &str| {
            document
                .select(&scraper::Selector::parse(selector).unwrap())
                .count()
        };
        assert_eq!(count("footer.status-bar > #lifecycle-state"), 1);
        assert_eq!(count("footer.status-bar #estimated-cost"), 1);
        assert_eq!(
            count(".chat-heading :is(#estimated-cost, #lifecycle-state)"),
            0
        );
        assert_eq!(count(".chat-heading #companion-control"), 1);
        assert_eq!(count(".chat-controls #chat-send"), 1);
        assert_eq!(
            count("#estimated-cost button[data-open-global-settings]"),
            1
        );
        let visible_cost = document
            .select(&scraper::Selector::parse("#estimated-cost").unwrap())
            .next()
            .unwrap()
            .text()
            .collect::<String>();
        let visible_cost = visible_cost
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        assert_eq!(visible_cost, "Est. cost: $0.000");
        let help = document
            .select(&scraper::Selector::parse("#estimated-cost-help").unwrap())
            .next()
            .unwrap()
            .text()
            .collect::<String>();
        assert!(help.contains("not provider billing"));
        assert!(!help.contains("Last completed turn"));
        assert!(index.contains("id=\"global-settings-popover\""));
        assert!(index.contains("aria-labelledby=\"global-settings-heading\""));
        assert!(index.contains("id=\"global-settings-trigger\""));
        assert!(!index.contains("id=\"currency-form\""));
    }

    #[test]
    fn should_format_estimated_costs_and_limits_compactly() {
        assert_eq!(format_cost(0.0), "0.000");
        assert_eq!(format_cost(0.0234), "0.023");
        assert_eq!(format_cost(0.000123), "0.000");
        assert_eq!(format_cost(1.23456), "1.235");
        assert_eq!(format_cost_limit(0.5), "0.50");
        assert_eq!(format_cost_limit(7.5), "7.50");
    }

    #[test]
    fn should_render_cumulative_expenditure_with_limit_when_enforcement_is_enabled() {
        let status = BudgetStatus {
            expenditure: 0.0234,
            loaded: true,
            error: None,
        };
        let view = EstimatedCostView::new(&status, true, 2.0, "$");
        let html = render_estimated_cost_update(&view).expect("cost should render");

        assert!(html.contains("id=\"estimated-cost\""));
        assert!(html.contains("hx-swap-oob=\"innerHTML\""));
        assert!(html.contains("Est. cost:"));
        assert!(html.contains("$0.023 / $2.00"));
        assert!(html.contains("id=\"estimated-cost-help\""));
        assert!(html.contains("amount after the slash is the configured global spending limit"));
        assert!(html.contains("not provider billing"));
        assert!(!html.contains("Last completed turn"));
        assert!(!html.contains("class=\"estimated-cost-incomplete\""));
    }

    #[test]
    fn should_render_only_cumulative_expenditure_when_enforcement_is_disabled() {
        let status = BudgetStatus {
            expenditure: 0.0234,
            loaded: true,
            error: None,
        };
        let view = EstimatedCostView::new(&status, false, 2.0, "$");
        let html = render_estimated_cost_update(&view).expect("cost should render");

        assert!(html.contains("$0.023"));
        assert!(!html.contains("/ $2.00"));
        assert!(html.contains("Budget enforcement is disabled, so no spending limit is shown"));
    }

    #[test]
    fn should_show_unavailable_cumulative_expenditure_when_storage_failed() {
        let status = BudgetStatus {
            expenditure: 0.0,
            loaded: false,
            error: Some("saved spending could not be read".to_owned()),
        };
        let view = EstimatedCostView::new(&status, true, 2.0, "$");
        let html = render_estimated_cost_update(&view).expect("cost should render");

        assert!(html.contains("Est. cost:"));
        assert!(html.contains("unavailable"));
        assert!(html.contains("saved spending could not be read"));
        assert!(html.contains("class=\"estimated-cost-incomplete\""));
        assert!(!html.contains("Est. cost: $0.000"));
    }

    #[test]
    fn should_render_the_fortress_persona_selector_only_when_loaded() {
        let personas = [
            PersonaSummary {
                id: "global".to_owned(),
                name: "Global".to_owned(),
                persona_text: String::new(),
                built_in: true,
            },
            PersonaSummary {
                id: "fortress".to_owned(),
                name: "Chronicler".to_owned(),
                persona_text: String::new(),
                built_in: false,
            },
        ];
        let unloaded =
            render_persona_selector(&personas, Some("global"), &LifecycleStatus::default(), "")
                .unwrap();
        assert!(unloaded.contains("disabled"));
        assert!(!unloaded.contains("hx-post"));
        let loaded = LifecycleStatus {
            state: LifecycleState::MapLoaded,
            fortress_persona_id: Some("fortress".to_owned()),
            ..LifecycleStatus::default()
        };
        let html = render_persona_selector(&personas, Some("global"), &loaded, "").unwrap();
        assert!(html.contains("Persona: Chronicler"));
        assert!(html.contains("popovertarget=\"navigation-persona-popover\""));
        let menu =
            render_navigation_fortress_personas(&personas, Some("global"), &loaded, "").unwrap();
        assert!(menu.contains("Use global Persona (Global)"));
        assert!(menu.contains("cached prompt context"));
        assert!(menu.contains("aria-label=\"Selected\">✓</span> Chronicler"));
    }

    #[test]
    fn should_distinguish_an_existing_custom_none_persona_from_the_builtin() {
        let personas = [
            PersonaSummary {
                id: "builtin-default".to_owned(),
                name: "None".to_owned(),
                persona_text: String::new(),
                built_in: true,
            },
            PersonaSummary {
                id: "custom".to_owned(),
                name: "None".to_owned(),
                persona_text: "Custom instructions".to_owned(),
                built_in: false,
            },
        ];
        let menu = render_global_settings(
            &[],
            None,
            &personas,
            "custom",
            "$",
            BudgetSafeguardView::global(true, false, 2.0, 0.0, "$", None),
            "",
        )
        .unwrap();
        assert!(menu.contains(">None</option>"));
        assert!(menu.contains(">None (custom)</option>"));
        assert!(menu.contains("id=\"budget-expenditure\""));
        assert!(menu.contains("data-budget-reset"));
        assert!(menu.contains(">Reset</button>"));
        let selector = render_persona_selector(
            &personas,
            Some("custom"),
            &LifecycleStatus {
                state: LifecycleState::MapLoaded,
                ..LifecycleStatus::default()
            },
            "",
        )
        .unwrap();
        assert!(selector.contains("Persona: None (custom) (global)"));
    }

    #[test]
    fn lifecycle_content_should_show_loaded_fortress_name_and_escape_it() {
        let lifecycle = LifecycleStatus {
            state: LifecycleState::MapLoaded,
            fortress_name: Some("<Bridgedmine>".to_owned()),
            session_id: Some("a".to_owned()),
            fortress_persona_id: None,
        };

        let rendered = render_lifecycle_state_content(&lifecycle, None).unwrap();

        assert!(
            rendered.contains("data-lifecycle-state=\"map-loaded\"")
                && rendered.contains("Fortress loaded")
                && rendered.contains("&#60;Bridgedmine&#62;")
                && !rendered.contains("<Bridgedmine>")
        );
    }

    /// When the installation needs the user, the pill names the mod rather than
    /// the fortress - but it still remembers which fortress was last open, and it
    /// must not hand out a session id, because that state came from scripts this
    /// build does not trust yet.
    #[test]
    fn lifecycle_content_should_report_the_mod_instead_of_the_fortress() {
        let lifecycle = LifecycleStatus {
            state: LifecycleState::MapLoaded,
            fortress_name: Some("Bridgedmine".to_owned()),
            session_id: Some("a".to_owned()),
            fortress_persona_id: None,
        };

        let rendered = render_lifecycle_state_content(
            &lifecycle,
            Some("DFCompanion mod needs update/install"),
        )
        .unwrap();

        assert!(
            rendered.contains("data-lifecycle-state=\"mod-unavailable\"")
                && rendered.contains("DFCompanion mod needs update/install")
                && rendered.contains("Last fortress: Bridgedmine"),
            "{rendered}"
        );
        assert!(
            rendered.contains("data-fortress-session=\"\""),
            "an untrusted installation must not publish a fortress session: {rendered}"
        );

        let restarting =
            render_lifecycle_state_content(&lifecycle, Some("Restart Dwarf Fortress")).unwrap();
        assert!(
            restarting.contains("data-lifecycle-state=\"mod-unavailable\"")
                && restarting.contains("Restart Dwarf Fortress")
                && !restarting.contains("needs update/install"),
            "{restarting}"
        );
    }

    #[test]
    fn lifecycle_content_should_show_last_fortress_after_unload() {
        let lifecycle = LifecycleStatus {
            state: LifecycleState::WorldLoaded,
            fortress_name: Some("Bridgedmine".to_owned()),
            session_id: Some("a".to_owned()),
            fortress_persona_id: None,
        };

        let rendered = render_lifecycle_state_content(&lifecycle, None).unwrap();

        assert!(
            rendered.contains("data-lifecycle-state=\"world-loaded\"")
                && rendered.contains("No fortress loaded")
                && rendered.contains("last: Bridgedmine")
        );
    }

    #[test]
    fn lifecycle_content_should_distinguish_dfhack_from_world_state() {
        let disconnected =
            render_lifecycle_state_content(&LifecycleStatus::default(), None).unwrap();
        let no_world = render_lifecycle_state_content(
            &LifecycleStatus {
                state: LifecycleState::Initialized,
                fortress_name: None,
                session_id: None,
                fortress_persona_id: None,
            },
            None,
        )
        .unwrap();

        assert!(
            disconnected.contains("DFHack unavailable")
                && no_world.contains("DFHack connected")
                && no_world.contains("No world loaded")
        );
    }

    #[test]
    fn chat_state_content_matches_each_state() {
        for (state, text) in [
            (ChatState::Idle, "Running"),
            (ChatState::Processing, "Waiting for AI response"),
            (ChatState::Blocked, "Blocked"),
            (ChatState::Paused, "Paused"),
        ] {
            let status = render_chat_state_content(state).expect("state should render");
            assert!(status.contains(&format!(">{text}</span>")), "{status}");
            assert!(!status.contains("<button"), "{status}");
        }
    }

    #[test]
    fn should_offer_the_action_matching_the_chat_state() {
        for state in [ChatState::Idle, ChatState::Processing] {
            let actions = render_chat_actions(state).expect("actions should render");
            assert!(actions.contains("aria-label=\"Pause companion\""));
            assert!(actions.contains(">Pause</button>"));
        }
        let paused = render_chat_actions(ChatState::Paused).expect("actions should render");
        assert!(paused.contains("aria-label=\"Resume companion\""));
        assert!(paused.contains(">Resume</button>"));

        let blocked = render_chat_actions(ChatState::Blocked).expect("actions should render");
        assert!(blocked.contains("hx-post=\"/chat/resume\""));
        assert!(blocked.contains("Resume AI processing"));
        assert!(!blocked.contains("/api/companion-pause"));
    }

    #[test]
    fn all_categories_render_standard_headers_and_escape_plain_text() {
        let cases = [
            (DisplayMessageKind::Status, "Status", "status"),
            (DisplayMessageKind::Warning, "Warning", "warning"),
            (DisplayMessageKind::Diagnostic, "Diagnostic", "diagnostic"),
            (DisplayMessageKind::Tracing, "Tracing", "tracing"),
        ];
        for (kind, label, key) in cases {
            let rendered = render_notification(4, &DisplayMessage::new(kind, "a < b"), false)
                .expect("notification should render");
            assert!(
                rendered.contains(&format!("data-kind=\"{key}\"")),
                "{rendered}"
            );
            assert!(
                rendered.contains(&format!("title=\"{label}\"")),
                "{rendered}"
            );
            assert!(rendered.contains("class=\"notification-icon\" aria-hidden=\"true\""));
            if kind == DisplayMessageKind::Warning {
                assert!(rendered.contains("<span>Warning:</span>"));
            } else {
                assert!(
                    rendered.contains(&format!("<span class=\"visually-hidden\">{label}:</span>"))
                );
            }
            assert!(rendered.contains("a &#60; b"), "{rendered}");
            assert!(!rendered.contains("<b>"), "{rendered}");
        }
    }

    #[test]
    fn configuration_list_renders_empty_state() {
        let rendered = model_management(&[]);
        assert!(rendered.contains("aria-label=\"Add model profile\""));
        assert!(rendered.contains("<template data-new-row>"));
        assert!(rendered.contains("Add a provider using Settings"));
    }

    fn model_management(configurations: &[ConfigurationListItem]) -> String {
        let repository = crate::ai_config::ConfigurationRepository::in_memory();
        if !configurations.is_empty() {
            let id = repository
                .create_provider(
                    "Provider",
                    genai::adapter::AdapterKind::OpenAIResp,
                    "https://example.com/",
                )
                .unwrap();
            for configuration in configurations {
                crate::ai_config::tests::create_model_for_provider(
                    &repository,
                    &id,
                    &configuration.name,
                    "test-model",
                )
                .unwrap();
            }
        }
        render_management(
            repository
                .management_snapshot(crate::ai_config::ManagementKind::Models)
                .unwrap(),
            &[],
            false,
            false,
            "$",
        )
        .unwrap()
    }

    #[test]
    fn should_render_accessible_add_controls_without_live_blank_rows() {
        let repository = crate::ai_config::ConfigurationRepository::in_memory();
        for (kind, label, discard_label) in [
            (
                crate::ai_config::ManagementKind::Personas,
                "Add persona",
                "Discard new Persona",
            ),
            (
                crate::ai_config::ManagementKind::Providers,
                "Add provider",
                "Discard new provider",
            ),
            (
                crate::ai_config::ManagementKind::Models,
                "Add model profile",
                "Discard new profile",
            ),
        ] {
            let list = render_management(
                repository.management_snapshot(kind).unwrap(),
                &[],
                false,
                false,
                "$",
            )
            .unwrap();
            let document = scraper::Html::parse_fragment(&list);
            let button = document
                .select(&scraper::Selector::parse("button[data-management-add]").unwrap())
                .next()
                .unwrap();
            assert_eq!(button.value().attr("aria-label"), Some(label));
            assert_eq!(button.value().attr("title"), Some(label));
            assert_eq!(button.text().collect::<String>(), format!("+ {label}"));
            assert_eq!(
                document
                    .select(
                        &scraper::Selector::parse(".management-rows > [data-draft-row]").unwrap()
                    )
                    .count(),
                0
            );
            assert_eq!(
                document
                    .select(&scraper::Selector::parse("template[data-new-row]").unwrap())
                    .count(),
                1
            );
            let template = document
                .select(&scraper::Selector::parse("template[data-new-row]").unwrap())
                .next()
                .unwrap();
            let prototype = scraper::Html::parse_fragment(&template.inner_html());
            let name = prototype
                .select(
                    &scraper::Selector::parse(
                        "form[data-draft-form] > details > label.management-row-name > input[name=name]",
                    )
                    .unwrap(),
                )
                .next()
                .unwrap();
            let name_label = name.parent().and_then(scraper::ElementRef::wrap).unwrap();
            assert_eq!(name_label.value().attr("for"), name.value().attr("id"));
            assert_eq!(
                prototype
                    .select(&scraper::Selector::parse("[name=name]").unwrap())
                    .count(),
                1
            );
            let discard = prototype
                .select(&scraper::Selector::parse("[data-stage-delete]").unwrap())
                .next()
                .unwrap();
            assert_eq!(discard.text().collect::<String>(), discard_label);
            assert!(prototype
                .select(&scraper::Selector::parse("[data-deleted-row]").unwrap())
                .next()
                .is_none());
        }
    }

    #[test]
    fn configuration_list_renders_and_escapes_configuration() {
        let configuration = item("test-id", "<script>bad</script>", true);
        let rendered = model_management(&[configuration]);

        assert!(rendered.contains("&#60;script&#62;bad&#60;/script&#62;"));
        assert!(!rendered.contains("<script>bad</script>"));
        assert!(rendered.contains("test-model"));
        assert!(!rendered.contains(">Select</button>"));
        assert!(rendered.contains("data-draft-row"));
        assert!(rendered.contains("data-management-apply"));
    }

    #[test]
    fn should_show_provider_without_linking_to_provider_management_from_model_list() {
        let rendered = model_management(&[item("configuration-id", "Test", false)]);
        assert!(!rendered.contains("href=\"/ai-providers\""));
    }

    #[test]
    fn should_render_independently_editable_profile_rows() {
        let rendered = model_management(&[
            item("first", "First profile", true),
            item("second", "Second profile", true),
        ]);
        let document = scraper::Html::parse_fragment(&rendered);
        assert_eq!(
            document
                .select(
                    &scraper::Selector::parse(
                        ".management-rows > [data-draft-row] > form[data-draft-form] > details"
                    )
                    .unwrap()
                )
                .count(),
            2
        );
        assert!(!rendered.contains("data-editor-close"));
        assert!(!rendered.contains("data-editor-save"));
    }

    #[test]
    fn active_configuration_marks_active_and_flags_missing_key() {
        let configurations = [item("id-1", "First", false), item("id-2", "Second", true)];

        let rendered = render_active_configuration(&configurations, Some("id-2"), true)
            .expect("selector should render");

        assert!(rendered.contains("hx-partial"));
        assert!(rendered.contains("popovertarget=\"navigation-model-popover\""));
        assert!(rendered.contains("Model: Second"));
        let menu = render_navigation_models(&configurations, Some("id-2"), "").unwrap();
        assert!(menu.contains("aria-label=\"Selected\">✓</span> Second"));
        assert!(menu.contains("(API key needed)"));

        let plain = render_active_configuration(&configurations, Some("id-2"), false)
            .expect("selector should render");
        assert!(!plain.contains("hx-swap-oob"));
    }

    #[test]
    fn model_management_should_render_optional_pricing_fields() {
        let repository = crate::ai_config::ConfigurationRepository::in_memory();
        let provider = repository
            .create_provider(
                "Provider",
                genai::adapter::AdapterKind::OpenAIResp,
                "https://example.com/",
            )
            .unwrap();
        repository
            .create_model_for_provider_with_settings(
                &provider,
                crate::ai_config::ModelSettingsInput {
                    name: "Priced",
                    model_id: "test-model",
                    token_budget: TokenBudget {
                        context_window_tokens: crate::ai_config::DEFAULT_CONTEXT_WINDOW_TOKENS,
                        max_output_tokens: crate::ai_config::DEFAULT_MAX_OUTPUT_TOKENS,
                    },
                    reasoning_mode: ReasoningMode::Default,
                    pricing: ModelPricing {
                        input_per_million: Some(3.0),
                        cached_input_per_million: Some(0.3),
                        output_per_million: Some(15.0),
                    },
                },
            )
            .unwrap();
        let rendered = render_management(
            repository
                .management_snapshot(crate::ai_config::ManagementKind::Models)
                .unwrap(),
            &[],
            false,
            false,
            "€",
        )
        .unwrap();
        let document = scraper::Html::parse_fragment(&rendered);
        let row = document
            .select(&scraper::Selector::parse("[data-draft-row][data-id]").unwrap())
            .next()
            .unwrap();
        assert_eq!(
            row.select(&scraper::Selector::parse(".token-price-grid label").unwrap())
                .map(|element| element.text().collect::<String>())
                .collect::<Vec<_>>(),
            vec!["Input price", "Cached input price", "Output price"],
            "labels within first pricing row"
        );
        assert!(row
            .select(&scraper::Selector::parse(".token-price-note").unwrap())
            .any(|note| note.text().collect::<String>() == "Prices in € per 1M tokens."));
        assert_eq!(
            row.select(&scraper::Selector::parse("[data-draft-form] .model-pricing > p").unwrap())
                .map(|element| element.text().collect::<String>())
                .collect::<Vec<_>>(),
            vec!["Prices in € per 1M tokens."],
            "the pricing note is the only paragraph inside the pricing fieldset"
        );
        let help_button = row
            .select(
                &scraper::Selector::parse(
                    ".model-pricing legend .model-help-button[popovertarget]",
                )
                .unwrap(),
            )
            .next()
            .unwrap();
        let help_id = help_button.value().attr("popovertarget").unwrap();
        let help = document
            .select(&scraper::Selector::parse(&format!("[id=\"{help_id}\"]")).unwrap())
            .next()
            .unwrap();
        assert!(help
            .text()
            .collect::<String>()
            .contains("currency selected in Settings > Global settings"));
        for (name, value) in [
            ("input_per_million", "3"),
            ("cached_input_per_million", "0.3"),
            ("output_per_million", "15"),
        ] {
            let input = row
                .select(&scraper::Selector::parse(&format!("[name={name}]")).unwrap())
                .next()
                .unwrap();
            assert_eq!(input.value().attr("type"), Some("number"));
            assert_eq!(input.value().attr("min"), Some("0"));
            assert_eq!(input.value().attr("value"), Some(value));
            assert_eq!(input.value().attr("required"), None);
        }
    }

    #[test]
    fn should_not_offer_an_api_key_field_in_model_management() {
        let rendered = model_management(&[item("id", "My config", false)]);
        assert!(!rendered.contains("name=\"api_key\""));
        assert!(rendered.contains("name=\"reasoning_mode\""));
    }

    #[test]
    fn model_configuration_should_combine_manual_entry_and_lazy_suggestions() {
        let rendered = model_management(&[item("id", "My config", false)]);

        assert!(rendered.contains("name=\"model_id\""));
        assert!(rendered.contains("type=\"text\""));
        assert!(rendered.contains("autocomplete=\"off\""));
        assert!(rendered.contains("data-configuration-model"));
        assert!(rendered.contains("data-configuration-models"));
        assert!(rendered.contains("role=\"combobox\""));
        assert!(rendered.contains("hx-trigger=\"model-suggestions\""));
        let document = scraper::Html::parse_fragment(&rendered);
        let picker = document
            .select(&scraper::Selector::parse("[data-model-picker]").unwrap())
            .next()
            .unwrap();
        let input = picker
            .select(&scraper::Selector::parse("[name=model_id]").unwrap())
            .next()
            .unwrap();
        let controls = input.value().attr("aria-controls").unwrap();
        assert_eq!(
            document
                .select(&scraper::Selector::parse(&format!("[id=\"{controls}\"]")).unwrap())
                .count(),
            1
        );
        assert_eq!(
            picker
                .select(&scraper::Selector::parse("select").unwrap())
                .count(),
            0
        );
        let toggle = picker
            .select(&scraper::Selector::parse("[data-model-suggestions-toggle]").unwrap())
            .next()
            .unwrap();
        let target = toggle
            .value()
            .attr("hx-target")
            .unwrap()
            .trim_start_matches('#');
        assert_eq!(
            document
                .select(&scraper::Selector::parse(&format!("[id=\"{target}\"]")).unwrap())
                .count(),
            1
        );
        assert!(!rendered.contains("Refresh models"));
        assert!(!rendered.contains("data-model-refresh"));
        assert!(!rendered.contains("list=\""));
    }

    #[test]
    fn model_forms_should_use_distinct_help_targets_and_describe_the_input_limit() {
        let rendered = model_management(&[item("id", "My config", false)]);
        let document = scraper::Html::parse_fragment(&rendered);
        let row = document
            .select(&scraper::Selector::parse("[data-draft-row][data-id]").unwrap())
            .next()
            .unwrap();
        let mut targets = Vec::new();
        for button in row
            .select(&scraper::Selector::parse("button.model-help-button[popovertarget]").unwrap())
        {
            let target = button.value().attr("popovertarget").unwrap().to_owned();
            assert!(!targets.contains(&target), "{target}");
            targets.push(target.clone());
            let target = scraper::Selector::parse(&format!("[id=\"{target}\"]")).unwrap();
            let help = document.select(&target).next().unwrap();
            assert!(help.value().attr("popover").is_some());
        }
        assert_eq!(targets.len(), 5);
        let inputs_selector =
            scraper::Selector::parse("[name=context_window_tokens], [name=max_output_tokens]")
                .unwrap();
        let inputs = row.select(&inputs_selector);
        let mut input_count = 0;
        for input in inputs {
            input_count += 1;
            let hint = input.value().attr("aria-describedby").unwrap();
            assert_eq!(
                document
                    .select(
                        &scraper::Selector::parse(&format!(
                            "[id=\"{}\"]",
                            hint.split_whitespace().next().unwrap()
                        ))
                        .unwrap()
                    )
                    .count(),
                1
            );
        }
        assert_eq!(input_count, 2);
        assert!(rendered.contains("At least 4,096 tokens must remain for input."));
    }

    #[test]
    fn model_discovery_result_should_render_selectable_model_suggestions() {
        let models = vec!["alpha".to_owned(), "beta".to_owned()];

        let rendered =
            render_model_discovery_result("profile", &models, "").expect("result should render");

        assert!(rendered.contains("Loaded 2 model suggestions."));
        assert!(rendered.contains("role=\"status\" aria-live=\"polite\""));
        assert!(rendered.contains("role=\"listbox\""));
        assert!(rendered.contains("id=\"profile-configuration-models\""));
        assert!(!rendered.contains("hx-swap-oob"));
        assert!(rendered.contains("data-model-value=\"alpha\">alpha</button>"));
        assert!(!rendered.contains("data-model-refresh"));
    }

    #[test]
    fn model_discovery_error_should_offer_only_retry_and_leave_manual_entry_untouched() {
        let rendered =
            render_model_discovery_result("profile", &["old-model".into()], "Discovery failed.")
                .expect("result should render");

        assert!(rendered.contains("Discovery failed."));
        assert!(!rendered.contains("hx-swap-oob"));
        assert!(rendered.contains("data-state=\"failed\""));
        assert!(rendered.contains("data-model-refresh>Refresh</button>"));
        assert_eq!(rendered.matches("role=\"option\"").count(), 1);
        assert!(!rendered.contains("old-model"));
        assert!(!rendered.contains("name=\"model_id\""));
    }

    #[test]
    fn should_not_offer_refresh_after_successful_empty_model_discovery() {
        let rendered = render_model_discovery_result("profile", &[], "").unwrap();
        assert!(rendered.contains("data-state=\"ready\""));
        assert!(rendered.contains("no model IDs"));
        assert!(!rendered.contains("data-model-refresh"));
    }
}
