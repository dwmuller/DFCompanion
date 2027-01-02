use std::{
    fs,
    path::PathBuf,
    sync::{
        atomic::{AtomicU64, Ordering},
        RwLock, RwLockReadGuard, RwLockWriteGuard,
    },
    time::Instant,
};

use directories::ProjectDirs;
use genai::{adapter::AdapterKind, chat::ReasoningEffort};
use rand::RngCore;
use serde::{Deserialize, Serialize};
use url::Url;

mod credentials;
mod management;
pub(crate) use management::{
    ManagementDraft, ManagementKind, ManagementRows, ManagementSnapshot, PersonaDraft,
    ProviderDraft,
};

pub fn project_dir() -> ProjectDirs {
    ProjectDirs::from("org", "DFCompanion", "DFCompanion")
        .expect("Could not locate the per-user project directory.")
}

const CONFIG_FILE_NAME: &str = "ai-configurations.json";
const MAX_NAME_BYTES: usize = 128;
pub(crate) const MAX_MODEL_ID_BYTES: usize = 256;
const MAX_URL_BYTES: usize = 512;
pub const MAX_PERSONA_TEXT_BYTES: usize = 16 * 1024;
pub const MAX_PROVIDER_NOTES_BYTES: usize = 4 * 1024;
pub const MAX_API_KEY_BYTES: usize = 4_096;
pub const DEFAULT_CONTEXT_WINDOW_TOKENS: u32 = 32_768;
pub const DEFAULT_MAX_OUTPUT_TOKENS: u32 = 8_192;
const MIN_REQUEST_INPUT_TOKENS: u32 = 4_096;
pub(crate) const DEFAULT_PERSONA_ID: &str = "builtin-default";

pub(crate) const fn default_context_window_tokens() -> u32 {
    DEFAULT_CONTEXT_WINDOW_TOKENS
}

pub(crate) const fn default_max_output_tokens() -> u32 {
    DEFAULT_MAX_OUTPUT_TOKENS
}

/// Case-insensitive alphabetical order for user-facing lists, with a
/// deterministic case-sensitive tiebreak.
pub(crate) fn compare_names(a: &str, b: &str) -> std::cmp::Ordering {
    a.to_lowercase()
        .cmp(&b.to_lowercase())
        .then_with(|| a.cmp(b))
}

/// In-memory token limits used to validate and build a model request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TokenBudget {
    pub context_window_tokens: u32,
    pub max_output_tokens: u32,
}

/// Persisted model-profile setting that controls provider reasoning effort.
#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ReasoningMode {
    #[default]
    Default,
    Off,
    Low,
    Medium,
    High,
}

impl ReasoningMode {
    pub const ALL: [Self; 5] = [
        Self::Default,
        Self::Off,
        Self::Low,
        Self::Medium,
        Self::High,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Default => "default",
            Self::Off => "off",
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Default => "Provider default",
            Self::Off => "Off",
            Self::Low => "Low",
            Self::Medium => "Medium",
            Self::High => "High",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|mode| mode.name() == name)
    }

    pub fn effort(self) -> Option<ReasoningEffort> {
        match self {
            Self::Default => None,
            Self::Off => Some(ReasoningEffort::Zero),
            Self::Low => Some(ReasoningEffort::Low),
            Self::Medium => Some(ReasoningEffort::Medium),
            Self::High => Some(ReasoningEffort::High),
        }
    }

    pub fn compaction_effort(self) -> ReasoningEffort {
        self.effort().unwrap_or(ReasoningEffort::Low)
    }
}

/// Optional manually entered prices, in one user-chosen currency per million
/// tokens. A missing value means that category's cost is unknown.
#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct ModelPricing {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input_per_million: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cached_input_per_million: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_per_million: Option<f64>,
}

impl ModelPricing {
    pub fn validate(&self) -> Result<(), String> {
        for (label, value) in [
            ("Input token", self.input_per_million),
            ("Cached input token", self.cached_input_per_million),
            ("Output token", self.output_per_million),
        ] {
            if let Some(value) = value {
                if !value.is_finite() || value < 0.0 {
                    return Err(format!(
                        "{label} price per million tokens must be a nonnegative number."
                    ));
                }
            }
        }
        Ok(())
    }

    pub fn is_empty(&self) -> bool {
        self.input_per_million.is_none()
            && self.cached_input_per_million.is_none()
            && self.output_per_million.is_none()
    }
}

/// In-memory model settings submitted by the profile UI; not persisted directly.
pub struct ModelSettingsInput<'a> {
    pub name: &'a str,
    pub model_id: &'a str,
    pub token_budget: TokenBudget,
    pub reasoning_mode: ReasoningMode,
    pub pricing: ModelPricing,
}

#[derive(Clone, Copy, Debug)]
pub struct SupportedAdapter {
    pub kind: AdapterKind,
    pub label: &'static str,
    pub name: &'static str,
}
impl SupportedAdapter {
    const fn new(kind: AdapterKind, label: &'static str, name: &'static str) -> Self {
        Self { kind, label, name }
    }
}

static SUPPORTED_ADAPTERS: &[SupportedAdapter] = &[
    SupportedAdapter::new(AdapterKind::OpenAI, "OpenAI Chat Completions", "OpenAI"),
    SupportedAdapter::new(AdapterKind::OpenAIResp, "OpenAI Responses", "OpenAIResp"),
    SupportedAdapter::new(AdapterKind::Anthropic, "Anthropic", "Anthropic"),
];

pub fn is_supported_interaction_method(method: AdapterKind) -> bool {
    SUPPORTED_ADAPTERS
        .iter()
        .any(|adapter| adapter.kind == method)
}

pub fn supported_interaction_method_label(method: AdapterKind) -> Option<&'static str> {
    match SUPPORTED_ADAPTERS
        .iter()
        .find(|adapter| adapter.kind == method)
    {
        Some(adapter) => Some(adapter.label),
        None => None,
    }
}
pub fn supported_interaction_method_name(method: AdapterKind) -> Option<&'static str> {
    match SUPPORTED_ADAPTERS
        .iter()
        .find(|adapter| adapter.kind == method)
    {
        Some(adapter) => Some(adapter.name),
        None => None,
    }
}
pub fn supported_interaction_method_from_name(name: &str) -> Option<AdapterKind> {
    SUPPORTED_ADAPTERS
        .iter()
        .find(|adapter| adapter.name == name)
        .map(|adapter| adapter.kind)
}

pub fn supported_interaction_methods() -> std::slice::Iter<'static, SupportedAdapter> {
    SUPPORTED_ADAPTERS.iter()
}

/// In-memory runtime configuration resolved from the active model profile and Persona.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct AiConfiguration {
    pub id: String,
    pub name: String,
    #[serde(alias = "method", deserialize_with = "deserialize_interaction_method")]
    pub interaction_method: AdapterKind,
    pub model_id: String,
    pub url: String,
    #[serde(alias = "system_text")]
    pub persona_text: String,
    #[serde(default = "default_context_window_tokens")]
    pub context_window_tokens: u32,
    #[serde(default = "default_max_output_tokens")]
    pub max_output_tokens: u32,
    #[serde(default)]
    pub reasoning_mode: ReasoningMode,
    #[serde(default)]
    pub pricing: ModelPricing,
}

/// Persisted model-independent behavior instructions, selectable globally or by fortress.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Persona {
    id: String,
    name: String,
    #[serde(alias = "system_text")]
    persona_text: String,
}

/// Safe Persona view model for management and selection UIs; contains no credentials.
#[derive(Clone, Debug)]
pub struct PersonaSummary {
    pub id: String,
    pub name: String,
    pub persona_text: String,
    pub built_in: bool,
}

impl PersonaSummary {
    pub(crate) fn display_name(&self) -> std::borrow::Cow<'_, str> {
        if !self.built_in && self.name.eq_ignore_ascii_case("None") {
            format!("{} (custom)", self.name).into()
        } else {
            self.name.as_str().into()
        }
    }
}

impl AiConfiguration {
    pub fn input_token_budget(&self) -> usize {
        (self.context_window_tokens - self.max_output_tokens) as usize
    }

    pub fn token_budget(&self) -> TokenBudget {
        TokenBudget {
            context_window_tokens: self.context_window_tokens,
            max_output_tokens: self.max_output_tokens,
        }
    }
}

pub(crate) fn deserialize_interaction_method<'de, D>(
    deserializer: D,
) -> Result<AdapterKind, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let value = String::deserialize(deserializer)?;
    match supported_interaction_method_from_name(&value) {
        Some(kind) => Ok(kind),
        None => Err(serde::de::Error::custom(
            "unsupported AI interaction method",
        )),
    }
}

/// Global selections to save together; named fields keep the model profile and Persona IDs
/// from being swapped at the call site. `None` clears the selection.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct GlobalSelections<'a> {
    pub(crate) active_model: Option<&'a str>,
    pub(crate) default_persona: Option<&'a str>,
}

/// Persisted local provider, profile, Persona, and global-selection metadata; contains no keys.
#[derive(Clone, Debug, Deserialize, Serialize, Default)]
#[serde(deny_unknown_fields)]
struct ConfigurationFile {
    providers: Vec<Provider>,
    configurations: Vec<ModelProfile>,
    active_id: Option<String>,
    #[serde(default)]
    personas: Vec<Persona>,
    #[serde(default)]
    active_persona_id: Option<String>,
}

/// Persisted configured provider; credentials remain in the OS vault under `id`.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Provider {
    id: String,
    name: String,
    #[serde(deserialize_with = "deserialize_interaction_method")]
    interaction_method: AdapterKind,
    url: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    notes: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    discovery: Option<DiscoveryOverride>,
}

/// Persisted provider-level model-list override, exposed in the configuration UI.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct DiscoveryOverride {
    pub url: String,
    #[serde(deserialize_with = "deserialize_interaction_method")]
    pub protocol: AdapterKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    approved_chat_origin: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    approved_discovery_origin: Option<String>,
}

/// In-memory discovery request and its vault credential; never serialized.
pub struct DiscoveryTarget {
    pub protocol: AdapterKind,
    pub url: String,
    pub custom: bool,
    pub key: Option<String>,
}

/// In-memory provider summary for the management UI; never contains a credential.
#[derive(Clone, Debug)]
pub struct ProviderSummary {
    pub id: String,
    pub name: String,
    pub interaction_method: AdapterKind,
    pub url: String,
    pub notes: String,
    pub profile_count: usize,
    pub api_key_saved: bool,
    pub discovery: Option<DiscoveryOverride>,
}

/// Persisted model and behavior settings referencing a provider; rendered in profile forms.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct ModelProfile {
    id: String,
    name: String,
    provider_id: String,
    model_id: String,
    context_window_tokens: u32,
    max_output_tokens: u32,
    reasoning_mode: ReasoningMode,
    #[serde(default, skip_serializing_if = "ModelPricing::is_empty")]
    pricing: ModelPricing,
}

/// Original combined configuration format accepted only for migration.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LegacyConfigurationFile {
    configurations: Vec<AiConfiguration>,
    active_id: Option<String>,
}

impl From<LegacyConfigurationFile> for ConfigurationFile {
    fn from(legacy: LegacyConfigurationFile) -> Self {
        let mut providers = Vec::with_capacity(legacy.configurations.len());
        let mut configurations = Vec::with_capacity(legacy.configurations.len());
        let mut personas = Vec::with_capacity(legacy.configurations.len());
        let mut active_persona_id = None;
        for configuration in legacy.configurations {
            let persona_id = format!("legacy-{}", configuration.id);
            if legacy.active_id.as_deref() == Some(&configuration.id) {
                active_persona_id = Some(persona_id.clone());
            }
            providers.push(Provider {
                id: configuration.id.clone(),
                name: configuration.name.clone(),
                interaction_method: configuration.interaction_method,
                url: configuration.url,
                notes: String::new(),
                discovery: None,
            });
            configurations.push(ModelProfile {
                provider_id: configuration.id.clone(),
                id: configuration.id,
                name: configuration.name.clone(),
                model_id: configuration.model_id,
                context_window_tokens: configuration.context_window_tokens,
                max_output_tokens: configuration.max_output_tokens,
                reasoning_mode: configuration.reasoning_mode,
                pricing: configuration.pricing,
            });
            personas.push(Persona {
                id: persona_id,
                name: configuration.name,
                persona_text: configuration.persona_text,
            });
        }
        Self {
            providers,
            configurations,
            active_id: legacy.active_id,
            personas,
            active_persona_id,
        }
    }
}

impl ConfigurationFile {
    fn resolved(&self, profile: &ModelProfile) -> Result<AiConfiguration, String> {
        let provider = self
            .providers
            .iter()
            .find(|provider| provider.id == profile.provider_id)
            .ok_or_else(|| "AI model profile refers to a missing provider.".to_owned())?;
        Ok(AiConfiguration {
            id: profile.id.clone(),
            name: profile.name.clone(),
            interaction_method: provider.interaction_method,
            model_id: profile.model_id.clone(),
            url: provider.url.clone(),
            persona_text: String::new(),
            context_window_tokens: profile.context_window_tokens,
            max_output_tokens: profile.max_output_tokens,
            reasoning_mode: profile.reasoning_mode,
            pricing: profile.pricing,
        })
    }

    fn provider_id_for_profile(&self, id: &str) -> Result<&str, String> {
        self.configurations
            .iter()
            .find(|profile| profile.id == id)
            .map(|profile| profile.provider_id.as_str())
            .ok_or_else(|| "AI configuration was not found.".to_owned())
    }
}

pub struct ConfigurationRepository {
    path: Option<PathBuf>,
    configurations: RwLock<ConfigurationFile>,
    vault: Box<dyn CredentialVault>,
    read_only: bool,
}

/// Non-secret vault identity and its optional association with a saved provider.
pub(crate) struct CredentialSummary {
    pub id: String,
    pub provider_name: Option<String>,
    /// For an orphaned key, the name of the deleted provider if the vault has it.
    pub deleted_provider_name: Option<String>,
    /// Identifier shown for the entry in the operating system credential vault.
    pub vault_identifier: String,
    pub saved: bool,
}

impl CredentialSummary {
    pub fn status(&self) -> &'static str {
        if self.saved {
            "Key saved"
        } else {
            "No key saved"
        }
    }
}

/// What the vault says about a saved key, without the key.
struct SavedKey {
    id: String,
    provider_name: Option<String>,
}

/// Keys are identified by provider ID; the provider's name is only a label.
trait CredentialVault: Send + Sync {
    fn list(&self) -> Result<Vec<SavedKey>, String>;
    fn get(&self, id: &str) -> Result<Option<String>, String>;
    fn save(&self, id: &str, provider_name: &str, key: &str) -> Result<(), String>;
    /// Updates the label of a saved key; does nothing if there is none.
    fn rename(&self, id: &str, provider_name: &str) -> Result<(), String>;
    fn forget(&self, id: &str) -> Result<(), String>;
}

#[cfg(not(test))]
fn default_vault() -> Box<dyn CredentialVault> {
    Box::new(credentials::OsCredentialVault)
}

#[cfg(test)]
fn default_vault() -> Box<dyn CredentialVault> {
    Box::<tests::TestVault>::default()
}

impl ConfigurationRepository {
    pub fn in_memory() -> Self {
        Self {
            path: None,
            configurations: RwLock::new(ConfigurationFile::default()),
            vault: default_vault(),
            read_only: false,
        }
    }

    pub fn load_default() -> Result<Self, String> {
        Self::load(project_dir().config_local_dir().join(CONFIG_FILE_NAME))
    }

    fn load(path: PathBuf) -> Result<Self, String> {
        let configurations = match fs::read(&path) {
            Ok(contents) => {
                let value: serde_json::Value = serde_json::from_slice(&contents)
                    .map_err(|error| format!("Could not read AI configurations: {error}"))?;
                if value.get("providers").is_some() {
                    serde_json::from_value::<ConfigurationFile>(value)
                        .map_err(|error| format!("Could not read AI configurations: {error}"))?
                } else {
                    let legacy: LegacyConfigurationFile = serde_json::from_value(value)
                        .map_err(|error| format!("Could not read AI configurations: {error}"))?;
                    legacy.into()
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                ConfigurationFile::default()
            }
            Err(error) => return Err(format!("Could not read AI configurations: {error}")),
        };
        validate_file(&configurations)?;
        Ok(Self {
            path: Some(path),
            configurations: RwLock::new(configurations),
            vault: default_vault(),
            read_only: false,
        })
    }

    pub(crate) fn set_read_only(&mut self) {
        self.read_only = true;
    }

    pub fn list(&self) -> Result<(Vec<AiConfiguration>, Option<String>), String> {
        let configurations = self.read()?;
        let mut profiles = configurations
            .configurations
            .iter()
            .map(|profile| configurations.resolved(profile))
            .collect::<Result<Vec<_>, _>>()?;
        profiles.sort_by(|a, b| compare_names(&a.name, &b.name).then_with(|| a.id.cmp(&b.id)));
        Ok((profiles, configurations.active_id.clone()))
    }

    /// Lists the built-in None Persona first, then custom Personas alphabetically.
    pub fn list_personas(&self) -> Result<(Vec<PersonaSummary>, Option<String>), String> {
        let current = self.read()?;
        let mut personas = vec![PersonaSummary {
            id: DEFAULT_PERSONA_ID.to_owned(),
            name: "None".to_owned(),
            persona_text: String::new(),
            built_in: true,
        }];
        let mut custom: Vec<_> = current
            .personas
            .iter()
            .map(|persona| PersonaSummary {
                id: persona.id.clone(),
                name: persona.name.clone(),
                persona_text: persona.persona_text.clone(),
                built_in: false,
            })
            .collect();
        custom.sort_by(|a, b| compare_names(&a.name, &b.name).then_with(|| a.id.cmp(&b.id)));
        personas.extend(custom);
        Ok((
            personas,
            Some(
                current
                    .active_persona_id
                    .as_deref()
                    .unwrap_or(DEFAULT_PERSONA_ID)
                    .to_owned(),
            ),
        ))
    }

    pub fn create_persona(&self, name: &str, persona_text: &str) -> Result<String, String> {
        validate_persona(name, persona_text)?;
        let mut current = self.write()?;
        ensure_unique_persona_name(&current.personas, name, None)?;
        let mut next = current.clone();
        let id = new_configuration_id()?;
        next.personas.push(Persona {
            id: id.clone(),
            name: name.trim().to_owned(),
            persona_text: persona_text.trim().to_owned(),
        });
        self.persist(&next)?;
        *current = next;
        Ok(id)
    }

    pub fn update_persona(&self, id: &str, name: &str, persona_text: &str) -> Result<(), String> {
        validate_persona(name, persona_text)?;
        let mut current = self.write()?;
        ensure_unique_persona_name(&current.personas, name, Some(id))?;
        let mut next = current.clone();
        let persona = next
            .personas
            .iter_mut()
            .find(|persona| persona.id == id)
            .ok_or_else(|| "Persona was not found or is built in.".to_owned())?;
        persona.name = name.trim().to_owned();
        persona.persona_text = persona_text.trim().to_owned();
        self.persist(&next)?;
        *current = next;
        Ok(())
    }

    pub fn delete_persona(&self, id: &str) -> Result<(), String> {
        let mut current = self.write()?;
        let mut next = current.clone();
        let before = next.personas.len();
        next.personas.retain(|persona| persona.id != id);
        if next.personas.len() == before {
            return Err("Persona was not found or is built in.".to_owned());
        }
        if next.active_persona_id.as_deref() == Some(id) {
            next.active_persona_id = None;
        }
        self.persist(&next)?;
        *current = next;
        Ok(())
    }

    pub fn set_active_persona(&self, id: Option<&str>) -> Result<(), String> {
        let mut current = self.write()?;
        let selected = id.filter(|id| *id != DEFAULT_PERSONA_ID);
        if selected.is_some_and(|id| !current.personas.iter().any(|persona| persona.id == id)) {
            return Err("Persona was not found. Choose another Persona.".to_owned());
        }
        let mut next = current.clone();
        next.active_persona_id = selected.map(str::to_owned);
        self.persist(&next)?;
        *current = next;
        Ok(())
    }

    /// Saves the global active model and default Persona together; validation or
    /// persistence failure leaves both unchanged.
    ///
    /// # Errors
    /// Returns an error when the Persona or model profile does not exist, or when the
    /// configuration cannot be persisted.
    pub(crate) fn set_global_selections(
        &self,
        selections: GlobalSelections<'_>,
    ) -> Result<(), String> {
        let mut current = self.write()?;
        let selected_persona = selections
            .default_persona
            .filter(|id| *id != DEFAULT_PERSONA_ID);
        if selected_persona
            .is_some_and(|id| !current.personas.iter().any(|persona| persona.id == id))
        {
            return Err("Persona was not found. Choose another Persona.".to_owned());
        }
        if selections.active_model.is_some_and(|id| {
            !current
                .configurations
                .iter()
                .any(|configuration| configuration.id == id)
        }) {
            return Err("AI configuration was not found. Choose another model profile.".to_owned());
        }
        let mut next = current.clone();
        next.active_id = selections.active_model.map(str::to_owned);
        next.active_persona_id = selected_persona.map(str::to_owned);
        self.persist(&next)?;
        *current = next;
        Ok(())
    }

    /// Returns the instructions of the Persona in effect for the given
    /// fortress, or an empty string when the built-in "None" Persona applies.
    pub fn active_persona_text(&self, fortress_persona_id: Option<&str>) -> Result<String, String> {
        let current = self.read()?;
        Self::persona_text(&current, fortress_persona_id)
    }

    fn persona_text(
        current: &ConfigurationFile,
        fortress_persona_id: Option<&str>,
    ) -> Result<String, String> {
        let persona_id = fortress_persona_id.or(current.active_persona_id.as_deref());
        match persona_id {
            None | Some(DEFAULT_PERSONA_ID) => Ok(String::new()),
            Some(id) => current
                .personas
                .iter()
                .find(|persona| persona.id == id)
                .map(|persona| persona.persona_text.clone())
                .ok_or_else(|| {
                    "The selected Persona no longer exists. Choose another Persona.".to_owned()
                }),
        }
    }

    pub fn active_for_persona(
        &self,
        fortress_persona_id: Option<&str>,
    ) -> Result<Option<AiConfiguration>, String> {
        let current = self.read()?;
        let persona_text = Self::persona_text(&current, fortress_persona_id)?;
        current
            .active_id
            .as_deref()
            .map(|id| {
                let profile = current
                    .configurations
                    .iter()
                    .find(|profile| profile.id == id)
                    .ok_or_else(|| "The active AI configuration was not found.".to_owned())?;
                let mut configuration = current.resolved(profile)?;
                configuration.persona_text = persona_text;
                Ok(configuration)
            })
            .transpose()
    }

    pub fn list_providers(&self) -> Result<Vec<ProviderSummary>, String> {
        static NEXT_LISTING: AtomicU64 = AtomicU64::new(1);
        let _span = tracing::debug_span!(
            target: "dfcompanion::provider_timing",
            "provider_listing",
            listing = NEXT_LISTING.fetch_add(1, Ordering::Relaxed)
        )
        .entered();
        let started = Instant::now();
        let lock_started = Instant::now();
        let current = self.read();
        tracing::debug!(
            target: "dfcompanion::provider_timing",
            elapsed_ms = lock_started.elapsed().as_secs_f64() * 1000.0,
            success = current.is_ok(),
            "configuration read lock"
        );
        let result = (|| {
            let current = current?;
            let mut providers: Vec<_> = current.providers.iter().collect();
            providers.sort_by(|a, b| compare_names(&a.name, &b.name).then_with(|| a.id.cmp(&b.id)));
            providers
                .into_iter()
                .enumerate()
                .map(|(index, provider)| {
                    let lookup_started = Instant::now();
                    let key = self.vault.get(&provider.id);
                    tracing::debug!(
                        target: "dfcompanion::provider_timing",
                        ordinal = index + 1,
                        elapsed_ms = lookup_started.elapsed().as_secs_f64() * 1000.0,
                        success = key.is_ok(),
                        "credential vault lookup"
                    );
                    Ok(ProviderSummary {
                        id: provider.id.clone(),
                        name: provider.name.clone(),
                        interaction_method: provider.interaction_method,
                        url: provider.url.clone(),
                        notes: provider.notes.clone(),
                        profile_count: current
                            .configurations
                            .iter()
                            .filter(|profile| profile.provider_id == provider.id)
                            .count(),
                        api_key_saved: key?.is_some(),
                        discovery: provider.discovery.clone(),
                    })
                })
                .collect::<Result<Vec<_>, String>>()
        })();
        tracing::debug!(
            target: "dfcompanion::provider_timing",
            elapsed_ms = started.elapsed().as_secs_f64() * 1000.0,
            success = result.is_ok(),
            "provider listing complete"
        );
        result
    }

    pub fn create_provider(
        &self,
        name: &str,
        interaction_method: AdapterKind,
        url: &str,
    ) -> Result<String, String> {
        validate_provider_fields(name, interaction_method, url)?;
        let mut current = self.write()?;
        ensure_unique_provider_name(&current.providers, name, None)?;
        let mut next = current.clone();
        let id = new_provider_id(&current.providers)?;
        next.providers.push(Provider {
            id: id.clone(),
            name: name.trim().to_owned(),
            interaction_method,
            url: normalize_url(url)?,
            notes: String::new(),
            discovery: None,
        });
        self.persist(&next)?;
        *current = next;
        Ok(id)
    }

    /// Deletes an unused provider; its credential remains available in API key management.
    pub fn delete_provider(&self, id: &str) -> Result<(), String> {
        let mut current = self.write()?;
        if !current.providers.iter().any(|provider| provider.id == id) {
            return Err("Provider was not found.".to_owned());
        }
        if current
            .configurations
            .iter()
            .any(|profile| profile.provider_id == id)
        {
            return Err(
                "Remove all model profiles using this provider before deleting it.".to_owned(),
            );
        }
        let mut next = current.clone();
        next.providers.retain(|provider| provider.id != id);
        self.persist(&next)?;
        *current = next;
        Ok(())
    }

    pub fn create_model_for_provider_with_settings(
        &self,
        provider_id: &str,
        input: ModelSettingsInput<'_>,
    ) -> Result<AiConfiguration, String> {
        let mut current = self.write()?;
        let provider = current
            .providers
            .iter()
            .find(|provider| provider.id == provider_id)
            .ok_or_else(|| "Provider was not found.".to_owned())?;
        validate_fields(
            provider.interaction_method,
            input.name,
            input.model_id,
            &provider.url,
            input.token_budget,
        )?;
        input.pricing.validate()?;
        ensure_unique_name(&current.configurations, input.name, None)?;
        let profile = ModelProfile {
            id: new_configuration_id()?,
            provider_id: provider_id.to_owned(),
            name: input.name.trim().to_owned(),
            model_id: input.model_id.trim().to_owned(),
            context_window_tokens: input.token_budget.context_window_tokens,
            max_output_tokens: input.token_budget.max_output_tokens,
            reasoning_mode: input.reasoning_mode,
            pricing: input.pricing,
        };
        let mut next = current.clone();
        next.configurations.push(profile.clone());
        let resolved = next.resolved(&profile)?;
        self.persist(&next)?;
        *current = next;
        Ok(resolved)
    }

    pub fn try_get(&self, id: &str) -> Result<Option<AiConfiguration>, String> {
        let configurations = self.read()?;
        configurations
            .configurations
            .iter()
            .find(|configuration| configuration.id == id)
            .map(|profile| configurations.resolved(profile))
            .transpose()
    }

    pub fn active(&self) -> Result<Option<AiConfiguration>, String> {
        self.active_for_persona(None)
    }

    #[cfg(test)]
    pub fn create(
        &self,
        name: &str,
        interaction_method: AdapterKind,
        model_id: &str,
        url: &str,
        persona_text: &str,
    ) -> Result<AiConfiguration, String> {
        let provider_id = self.create_provider(name, interaction_method, url)?;
        let mut profile = tests::create_model_for_provider(self, &provider_id, name, model_id)?;
        self.set_active(Some(&profile.id))?;
        let persona_id = self.create_persona(&format!("{name} Persona"), persona_text)?;
        self.set_active_persona(Some(&persona_id))?;
        profile.persona_text = persona_text.to_owned();
        Ok(profile)
    }

    /// Creates a model profile that shares an existing profile's provider and key.
    pub fn create_with_shared_provider(
        &self,
        existing_id: &str,
        name: &str,
        model_id: &str,
    ) -> Result<AiConfiguration, String> {
        let mut current = self.write()?;
        let existing = current
            .configurations
            .iter()
            .find(|profile| profile.id == existing_id)
            .ok_or_else(|| "AI configuration was not found.".to_owned())?;
        let resolved = current.resolved(existing)?;
        validate_fields(
            resolved.interaction_method,
            name,
            model_id,
            &resolved.url,
            resolved.token_budget(),
        )?;
        ensure_unique_name(&current.configurations, name, None)?;
        let mut profile = existing.clone();
        profile.id = new_configuration_id()?;
        profile.name = name.trim().to_owned();
        profile.model_id = model_id.trim().to_owned();
        let mut next = current.clone();
        next.configurations.push(profile.clone());
        let resolved = next.resolved(&profile)?;
        self.persist(&next)?;
        *current = next;
        Ok(resolved)
    }

    /// Updates model settings without changing the associated provider connection.
    pub fn update_model_settings(
        &self,
        id: &str,
        input: ModelSettingsInput<'_>,
    ) -> Result<AiConfiguration, String> {
        let mut current = self.write()?;
        let profile = current
            .configurations
            .iter()
            .find(|profile| profile.id == id)
            .ok_or_else(|| "AI configuration was not found.".to_owned())?;
        let existing = current.resolved(profile)?;
        validate_fields(
            existing.interaction_method,
            input.name,
            input.model_id,
            &existing.url,
            input.token_budget,
        )?;
        input.pricing.validate()?;
        ensure_unique_name(&current.configurations, input.name, Some(id))?;
        let mut next = current.clone();
        let profile = next
            .configurations
            .iter_mut()
            .find(|profile| profile.id == id)
            .ok_or_else(|| "AI configuration was not found.".to_owned())?;
        profile.name = input.name.trim().to_owned();
        profile.model_id = input.model_id.trim().to_owned();
        profile.context_window_tokens = input.token_budget.context_window_tokens;
        profile.max_output_tokens = input.token_budget.max_output_tokens;
        profile.reasoning_mode = input.reasoning_mode;
        profile.pricing = input.pricing;
        let profile = profile.clone();
        let resolved = next.resolved(&profile)?;
        self.persist(&next)?;
        *current = next;
        Ok(resolved)
    }

    pub fn delete(&self, id: &str) -> Result<bool, String> {
        let mut current = self.write()?;
        let mut next = current.clone();
        next.provider_id_for_profile(id)?;
        let original_len = next.configurations.len();
        next.configurations
            .retain(|configuration| configuration.id != id);
        if next.configurations.len() == original_len {
            return Err("AI configuration was not found.".to_owned());
        }
        let was_active = next.active_id.as_deref() == Some(id);
        if was_active {
            next.active_id = None;
        }
        self.persist(&next)?;
        *current = next;
        Ok(was_active)
    }

    pub fn set_active(&self, id: Option<&str>) -> Result<(), String> {
        let mut current = self.write()?;
        if id.is_some_and(|id| {
            !current
                .configurations
                .iter()
                .any(|configuration| configuration.id == id)
        }) {
            return Err("AI configuration was not found.".to_owned());
        }
        let mut next = current.clone();
        next.active_id = id.map(str::to_owned);
        self.persist(&next)?;
        *current = next;
        Ok(())
    }

    pub fn has_api_key(&self, id: &str) -> Result<bool, String> {
        let current = self.read()?;
        let provider_id = current.provider_id_for_profile(id)?;
        // Unlike reading the key, this must not fail for an entry that is not ours:
        // one such entry would take the whole model list with it.
        Ok(self.vault.list()?.iter().any(|key| key.id == provider_id))
    }

    #[cfg(test)]
    pub fn discovery_override_for_profile(
        &self,
        id: &str,
    ) -> Result<Option<DiscoveryOverride>, String> {
        let current = self.read()?;
        let provider_id = current.provider_id_for_profile(id)?;
        let provider = current
            .providers
            .iter()
            .find(|provider| provider.id == provider_id)
            .ok_or_else(|| "AI model profile refers to a missing provider.".to_owned())?;
        Ok(provider.discovery.clone())
    }

    #[cfg(test)]
    pub fn set_discovery_override(
        &self,
        id: &str,
        url: &str,
        protocol: Option<AdapterKind>,
        confirm_external: bool,
        confirm_shared: bool,
    ) -> Result<(), String> {
        let provider_id = self.read()?.provider_id_for_profile(id)?.to_owned();
        tests::set_provider_discovery_override(
            self,
            &provider_id,
            url,
            protocol,
            confirm_external,
            confirm_shared,
            None,
        )
    }

    /// Atomically checks the saved chat route and captures the approved discovery route and key.
    pub fn discovery_target_for_connection(
        &self,
        id: &str,
        method: AdapterKind,
        url: &str,
    ) -> Result<DiscoveryTarget, String> {
        let current = self.read()?;
        let provider_id = current.provider_id_for_profile(id)?;
        let provider = current
            .providers
            .iter()
            .find(|provider| provider.id == provider_id)
            .ok_or_else(|| "AI model profile refers to a missing provider.".to_owned())?;
        if provider.interaction_method != method
            || normalize_url(&provider.url)? != normalize_url(url)?
        {
            return Err(
                "The saved connection differs from the requested connection. Save changes or retry before using the API key."
                    .to_owned(),
            );
        }
        self.discovery_target(provider)
    }

    /// Captures a provider's discovery route and vault key.
    pub fn discovery_target_for_provider(&self, id: &str) -> Result<DiscoveryTarget, String> {
        let current = self.read()?;
        let provider = current
            .providers
            .iter()
            .find(|provider| provider.id == id)
            .ok_or_else(|| "Provider was not found.".to_owned())?;
        self.discovery_target(provider)
    }

    /// The caller holds the configuration lock while reading the provider and key.
    fn discovery_target(&self, provider: &Provider) -> Result<DiscoveryTarget, String> {
        let (protocol, url, custom) = match &provider.discovery {
            Some(discovery) => (discovery.protocol, discovery.url.clone(), true),
            None => (
                provider.interaction_method,
                normalize_url(&provider.url)?,
                false,
            ),
        };
        Ok(DiscoveryTarget {
            protocol,
            url,
            custom,
            key: self.vault.get(&provider.id)?,
        })
    }

    /// Reads a key only if the requested connection still matches the saved provider.
    pub fn api_key_for_connection(
        &self,
        id: &str,
        method: AdapterKind,
        url: &str,
    ) -> Result<Option<String>, String> {
        let current = self.read()?;
        let provider_id = current.provider_id_for_profile(id)?;
        let provider = current
            .providers
            .iter()
            .find(|provider| provider.id == provider_id)
            .ok_or_else(|| "AI model profile refers to a missing provider.".to_owned())?;
        if provider.interaction_method != method
            || normalize_url(&provider.url)? != normalize_url(url)?
        {
            return Err(
                "The saved connection differs from the requested connection. Save changes or retry before using the API key."
                    .to_owned(),
            );
        }
        self.vault.get(provider_id)
    }

    pub fn get_api_key_for_configuration(
        &self,
        configuration: &AiConfiguration,
    ) -> Result<String, String> {
        self.api_key_for_connection(
            &configuration.id,
            configuration.interaction_method,
            &configuration.url,
        )?
        .ok_or_else(|| "No API key is saved for this AI configuration.".to_owned())
    }

    #[cfg(test)]
    pub fn save_api_key(&self, id: &str, key: &str) -> Result<(), String> {
        validate_api_key(key)?;
        let current = self.write()?;
        let provider_id = current.provider_id_for_profile(id)?;
        let name = &current
            .providers
            .iter()
            .find(|provider| provider.id == provider_id)
            .unwrap()
            .name;
        self.vault.save(provider_id, name, key.trim())
    }

    pub fn save_provider_api_key(&self, id: &str, key: &str) -> Result<(), String> {
        validate_api_key(key)?;
        let current = self.write()?;
        let provider = current
            .providers
            .iter()
            .find(|provider| provider.id == id)
            .ok_or("Provider was not found.")?;
        self.vault.save(id, &provider.name, key.trim())
    }

    pub fn forget_provider_api_key(&self, id: &str) -> Result<(), String> {
        let current = self.write()?;
        if !current.providers.iter().any(|provider| provider.id == id)
            && !self.vault.list()?.iter().any(|saved| saved.id == id)
        {
            return Err("DFCompanion API key was not found.".to_owned());
        }
        self.vault.forget(id)
    }

    /// Lists providers in alphabetical order, with or without saved keys, followed by
    /// orphaned keys by the name of their deleted provider. Never reads any secret values.
    pub(crate) fn list_credentials(&self) -> Result<Vec<CredentialSummary>, String> {
        let current = self.read()?;
        let mut saved = self.vault.list()?;
        let mut providers: Vec<_> = current.providers.iter().collect();
        providers.sort_by(|a, b| compare_names(&a.name, &b.name).then_with(|| a.id.cmp(&b.id)));
        let mut entries: Vec<CredentialSummary> = providers
            .into_iter()
            .map(|provider| {
                let present = saved.iter().any(|key| key.id == provider.id);
                saved.retain(|key| key.id != provider.id);
                CredentialSummary {
                    id: provider.id.clone(),
                    provider_name: Some(provider.name.clone()),
                    deleted_provider_name: None,
                    vault_identifier: credentials::entry_identifier(&provider.id),
                    saved: present,
                }
            })
            .collect();
        saved.sort_by(|a, b| {
            let name = |key: &SavedKey| key.provider_name.clone().unwrap_or_default();
            compare_names(&name(a), &name(b)).then_with(|| a.id.cmp(&b.id))
        });
        entries.extend(saved.into_iter().map(|key| CredentialSummary {
            vault_identifier: credentials::entry_identifier(&key.id),
            id: key.id,
            provider_name: None,
            deleted_provider_name: key.provider_name,
            saved: true,
        }));
        Ok(entries)
    }

    /// Deletes orphaned vault keys that are not associated with any defined provider.
    /// Provider-owned keys, unknown IDs, and duplicates are ignored. Returns the number
    /// of keys removed.
    pub(crate) fn forget_unassigned_api_keys(&self, ids: &[String]) -> Result<usize, String> {
        let current = self.write()?;
        let listed = self.vault.list()?;
        let mut seen = std::collections::HashSet::new();
        let mut removed = 0;
        for id in ids {
            if !seen.insert(id.as_str())
                || current.providers.iter().any(|provider| provider.id == *id)
                || !listed.iter().any(|existing| existing.id == *id)
            {
                continue;
            }
            self.vault.forget(id)?;
            removed += 1;
        }
        Ok(removed)
    }

    fn read(&self) -> Result<RwLockReadGuard<'_, ConfigurationFile>, String> {
        self.configurations
            .read()
            .map_err(|_| "AI configurations are unavailable.".to_owned())
    }

    fn write(&self) -> Result<RwLockWriteGuard<'_, ConfigurationFile>, String> {
        if self.read_only {
            return Err("AI configuration cannot be changed in read-only mode.".to_owned());
        }
        self.configurations
            .write()
            .map_err(|_| "AI configurations are unavailable.".to_owned())
    }

    fn persist(&self, configurations: &ConfigurationFile) -> Result<(), String> {
        let Some(path) = &self.path else {
            return Ok(());
        };
        let parent = path
            .parent()
            .ok_or_else(|| "Could not locate the AI settings directory.".to_owned())?;
        fs::create_dir_all(parent)
            .map_err(|error| format!("Could not create the AI settings directory: {error}"))?;
        let serialized = serde_json::to_vec_pretty(configurations)
            .map_err(|error| format!("Could not serialize AI configurations: {error}"))?;
        let temporary_path = path.with_extension("json.tmp");
        fs::write(&temporary_path, serialized)
            .map_err(|error| format!("Could not save AI configurations: {error}"))?;
        fs::rename(&temporary_path, path)
            .map_err(|error| format!("Could not save AI configurations: {error}"))
    }
}

fn validate_file(file: &ConfigurationFile) -> Result<(), String> {
    let mut provider_ids = std::collections::HashSet::new();
    for provider in &file.providers {
        if provider.id.is_empty() || !provider_ids.insert(provider.id.as_str()) {
            return Err(
                "AI configuration file contains an invalid or duplicate provider ID.".to_owned(),
            );
        }
        if provider.name.trim().is_empty() || provider.name.trim().len() > MAX_NAME_BYTES {
            return Err("AI configuration file contains an invalid provider name.".to_owned());
        }
        validate_provider_notes(&provider.notes)?;
        if !is_supported_interaction_method(provider.interaction_method) {
            return Err("Unsupported AI interaction method.".to_owned());
        }
        normalize_url(&provider.url)?;
        if let Some(discovery) = &provider.discovery {
            if !matches!(
                discovery.protocol,
                AdapterKind::OpenAI | AdapterKind::Anthropic
            ) {
                return Err("Unsupported model-list protocol.".to_owned());
            }
            let url = normalize_discovery_url(&discovery.url)?;
            let chat_origin = url_origin(&provider.url)?;
            let discovery_origin = url_origin(&url)?;
            let external = discovery_origin != chat_origin;
            if external
                && (discovery.approved_chat_origin.as_deref() != Some(&chat_origin)
                    || discovery.approved_discovery_origin.as_deref() != Some(&discovery_origin))
            {
                return Err("The external model-list origin has not been approved.".to_owned());
            }
        }
    }
    let mut ids = std::collections::HashSet::new();
    let mut names = std::collections::HashSet::new();
    for profile in &file.configurations {
        if profile.id.is_empty() || !ids.insert(profile.id.as_str()) {
            return Err("AI configuration file contains an invalid or duplicate ID.".to_owned());
        }
        let configuration = file.resolved(profile)?;
        validate_fields(
            configuration.interaction_method,
            &configuration.name,
            &configuration.model_id,
            &configuration.url,
            configuration.token_budget(),
        )?;
        configuration.pricing.validate()?;
        if !names.insert(configuration.name.to_lowercase()) {
            return Err(format!(
                "A model profile named \"{}\" already exists.",
                configuration.name
            ));
        }
    }
    let mut persona_ids = std::collections::HashSet::new();
    let mut persona_names = std::collections::HashSet::new();
    for persona in &file.personas {
        validate_persona(&persona.name, &persona.persona_text)?;
        if persona.id.is_empty() || !persona_ids.insert(persona.id.as_str()) {
            return Err(
                "AI configuration file contains an invalid or duplicate Persona ID.".to_owned(),
            );
        }
        if !persona_names.insert(persona.name.trim().to_lowercase()) {
            return Err(format!(
                "A Persona named \"{}\" already exists.",
                persona.name
            ));
        }
    }
    if file
        .active_persona_id
        .as_deref()
        .is_some_and(|id| id != DEFAULT_PERSONA_ID && !persona_ids.contains(id))
    {
        return Err("AI configuration file refers to a missing active Persona.".to_owned());
    }
    if file
        .active_id
        .as_ref()
        .is_some_and(|id| !ids.contains(id.as_str()))
    {
        return Err("AI configuration file refers to a missing active configuration.".to_owned());
    }
    Ok(())
}

fn validate_fields(
    interaction_method: AdapterKind,
    name: &str,
    model_id: &str,
    url: &str,
    token_budget: TokenBudget,
) -> Result<(), String> {
    if !is_supported_interaction_method(interaction_method) {
        return Err("Unsupported AI interaction method.".to_owned());
    }
    if name.trim().is_empty() || name.trim().len() > MAX_NAME_BYTES {
        return Err(format!(
            "Name must contain between 1 and {MAX_NAME_BYTES} bytes."
        ));
    }
    if model_id.trim().is_empty() || model_id.trim().len() > MAX_MODEL_ID_BYTES {
        return Err(format!(
            "Model ID must contain between 1 and {MAX_MODEL_ID_BYTES} bytes."
        ));
    }
    if url.trim().is_empty() || url.trim().len() > MAX_URL_BYTES {
        return Err(format!(
            "URL must contain between 1 and {MAX_URL_BYTES} bytes."
        ));
    }
    if token_budget.max_output_tokens == 0 {
        return Err("Maximum output tokens must be greater than zero.".to_owned());
    }
    if token_budget
        .context_window_tokens
        .saturating_sub(token_budget.max_output_tokens)
        < MIN_REQUEST_INPUT_TOKENS
    {
        return Err(format!(
            "Context window must provide at least {MIN_REQUEST_INPUT_TOKENS} input tokens after reserving maximum output tokens."
        ));
    }
    normalize_url(url).map(|_| ())
}

fn validate_persona(name: &str, persona_text: &str) -> Result<(), String> {
    if name.trim().is_empty() || name.trim().len() > MAX_NAME_BYTES {
        return Err(format!(
            "Persona name must contain between 1 and {MAX_NAME_BYTES} bytes."
        ));
    }
    if persona_text.trim().is_empty() || persona_text.trim().len() > MAX_PERSONA_TEXT_BYTES {
        return Err(format!(
            "Persona instructions must contain between 1 and {MAX_PERSONA_TEXT_BYTES} bytes."
        ));
    }
    Ok(())
}

fn ensure_unique_persona_name(
    personas: &[Persona],
    name: &str,
    exclude_id: Option<&str>,
) -> Result<(), String> {
    let normalized = name.trim().to_lowercase();
    let unchanged_reserved_name = personas.iter().any(|persona| {
        Some(persona.id.as_str()) == exclude_id && persona.name.trim().eq_ignore_ascii_case("none")
    });
    if (normalized == "none" && !unchanged_reserved_name)
        || personas.iter().any(|persona| {
            Some(persona.id.as_str()) != exclude_id
                && persona.name.trim().to_lowercase() == normalized
        })
    {
        return Err(format!(
            "A Persona named \"{}\" already exists.",
            name.trim()
        ));
    }
    Ok(())
}

fn apply_provider_connection(
    file: &mut ConfigurationFile,
    id: &str,
    name: &str,
    interaction_method: AdapterKind,
    url: &str,
    confirm_connection_change: bool,
    expected_connection: Option<(AdapterKind, &str)>,
) -> Result<(), String> {
    validate_provider_fields(name, interaction_method, url)?;
    ensure_unique_provider_name(&file.providers, name, Some(id))?;
    let provider = file
        .providers
        .iter_mut()
        .find(|provider| provider.id == id)
        .ok_or_else(|| "Provider was not found.".to_owned())?;
    if let Some((method, url)) = expected_connection {
        if provider.interaction_method != method
            || normalize_url(&provider.url)? != normalize_url(url)?
        {
            return Err("The provider connection changed while this form was open. Reload the form before saving.".to_owned());
        }
    }
    let normalized_url = normalize_url(url)?;
    if provider.discovery.is_some() && url_origin(&provider.url)? != url_origin(&normalized_url)? {
        return Err(
            "Remove the custom model-list endpoint before changing the chat service origin."
                .to_owned(),
        );
    }
    if (provider.interaction_method != interaction_method
        || normalize_url(&provider.url)? != normalized_url)
        && !confirm_connection_change
    {
        return Err("Confirm that changing the connection affects its profiles and may send the saved key to the new URL.".to_owned());
    }
    provider.name = name.trim().to_owned();
    provider.interaction_method = interaction_method;
    provider.url = normalized_url;
    Ok(())
}

fn apply_provider_discovery(
    file: &mut ConfigurationFile,
    provider_id: &str,
    url: &str,
    protocol: Option<AdapterKind>,
    confirm_external: bool,
    confirm_shared: bool,
    expected_connection: Option<(AdapterKind, &str)>,
) -> Result<(), String> {
    let provider = file
        .providers
        .iter()
        .find(|provider| provider.id == provider_id)
        .ok_or_else(|| "Provider was not found.".to_owned())?;
    if let Some((method, expected_url)) = expected_connection {
        if provider.interaction_method != method
            || normalize_url(&provider.url)? != normalize_url(expected_url)?
        {
            return Err("The provider connection changed while this form was open. Reload the form before saving.".to_owned());
        }
    }
    let discovery = if url.trim().is_empty() && protocol.is_none() {
        None
    } else {
        let protocol = protocol.ok_or_else(|| {
            "Choose a model-list protocol when specifying a model-list URL.".to_owned()
        })?;
        if !matches!(protocol, AdapterKind::OpenAI | AdapterKind::Anthropic) {
            return Err("Unsupported model-list protocol.".to_owned());
        }
        let url = normalize_discovery_url(url)?;
        let chat_origin = url_origin(&provider.url)?;
        let discovery_origin = url_origin(&url)?;
        let external = discovery_origin != chat_origin;
        if external && !confirm_external {
            return Err("Confirm that the provider's API key may be sent to the different model-list origin.".to_owned());
        }
        Some(DiscoveryOverride {
            url,
            protocol,
            approved_chat_origin: external.then_some(chat_origin),
            approved_discovery_origin: external.then_some(discovery_origin),
        })
    };
    if discovery != provider.discovery
        && file
            .configurations
            .iter()
            .filter(|profile| profile.provider_id == provider_id)
            .count()
            > 1
        && !confirm_shared
    {
        return Err(
            "Confirm that changing model discovery affects every profile sharing this provider."
                .to_owned(),
        );
    }
    file.providers
        .iter_mut()
        .find(|provider| provider.id == provider_id)
        .ok_or_else(|| "Provider was not found.".to_owned())?
        .discovery = discovery;
    Ok(())
}

pub(crate) fn validate_provider_notes(notes: &str) -> Result<(), String> {
    if notes.trim().len() > MAX_PROVIDER_NOTES_BYTES {
        return Err(format!(
            "Provider notes must contain at most {MAX_PROVIDER_NOTES_BYTES} bytes."
        ));
    }
    Ok(())
}

fn validate_provider_fields(name: &str, method: AdapterKind, url: &str) -> Result<(), String> {
    if name.trim().is_empty() || name.trim().len() > MAX_NAME_BYTES {
        return Err(format!(
            "Provider name must contain between 1 and {MAX_NAME_BYTES} bytes."
        ));
    }
    if !is_supported_interaction_method(method) {
        return Err("Unsupported AI interaction method.".to_owned());
    }
    if url.trim().is_empty()
        || url.trim().len() > MAX_URL_BYTES
        || normalize_url(url)?.len() > MAX_URL_BYTES
    {
        return Err(format!(
            "API URL must contain between 1 and {MAX_URL_BYTES} bytes."
        ));
    }
    Ok(())
}

fn validate_api_key(key: &str) -> Result<(), String> {
    if key.trim().is_empty() {
        return Err("API key cannot be empty.".to_owned());
    }
    if key.len() > MAX_API_KEY_BYTES {
        return Err("API key is too long.".to_owned());
    }
    Ok(())
}

pub(crate) fn normalize_url(url: &str) -> Result<String, String> {
    let mut parsed = parse_service_url(url, "API")?;
    let mut path = parsed.path().trim_end_matches('/').to_owned();
    for operation_path in [
        "/chat/completions",
        "/responses",
        "/messages",
        "/embeddings",
    ] {
        if path.ends_with(operation_path) {
            path.truncate(path.len() - operation_path.len());
            break;
        }
    }
    if !path.ends_with('/') {
        path.push('/');
    }
    parsed.set_path(&path);
    Ok(parsed.to_string())
}

pub(crate) fn normalize_discovery_url(url: &str) -> Result<String, String> {
    if url.trim().is_empty() || url.trim().len() > MAX_URL_BYTES {
        return Err(format!(
            "Model-list URL must contain between 1 and {MAX_URL_BYTES} bytes."
        ));
    }
    let normalized = parse_service_url(url, "Model-list")?.to_string();
    if normalized.len() > MAX_URL_BYTES {
        return Err(format!(
            "Model-list URL must contain between 1 and {MAX_URL_BYTES} bytes after normalization."
        ));
    }
    Ok(normalized)
}

fn parse_service_url(url: &str, label: &str) -> Result<Url, String> {
    let parsed = Url::parse(url.trim()).map_err(|error| format!("Invalid {label} URL: {error}"))?;
    let local_http = parsed.scheme() == "http"
        && parsed
            .host_str()
            .is_some_and(|host| matches!(host, "localhost" | "127.0.0.1" | "::1" | "[::1]"));
    if parsed.scheme() != "https" && !local_http {
        return Err(format!(
            "{label} URL must use HTTPS (HTTP is allowed only for localhost)."
        ));
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(format!("{label} URL must not contain user information."));
    }
    if parsed.query().is_some() || parsed.fragment().is_some() {
        return Err(format!("{label} URL must not contain a query or fragment."));
    }
    Ok(parsed)
}

fn url_origin(url: &str) -> Result<String, String> {
    let url = Url::parse(url).map_err(|error| format!("Invalid service URL: {error}"))?;
    Ok(url.origin().ascii_serialization())
}

fn ensure_unique_name(
    configurations: &[ModelProfile],
    name: &str,
    except_id: Option<&str>,
) -> Result<(), String> {
    if configurations.iter().any(|configuration| {
        Some(configuration.id.as_str()) != except_id
            && configuration.name.eq_ignore_ascii_case(name.trim())
    }) {
        return Err(format!(
            "A model profile named \"{}\" already exists.",
            name.trim()
        ));
    }
    Ok(())
}

fn ensure_unique_provider_name(
    providers: &[Provider],
    name: &str,
    except_id: Option<&str>,
) -> Result<(), String> {
    if providers.iter().any(|provider| {
        Some(provider.id.as_str()) != except_id && provider.name.eq_ignore_ascii_case(name.trim())
    }) {
        return Err(format!(
            "A provider named \"{}\" already exists.",
            name.trim()
        ));
    }
    Ok(())
}

/// A provider ID also names its vault entry, which holds only the start of it.
fn new_provider_id(providers: &[Provider]) -> Result<String, String> {
    loop {
        let id = new_configuration_id()?;
        if !providers
            .iter()
            .any(|provider| credentials::share_entry(&provider.id, &id))
        {
            return Ok(id);
        }
    }
}

fn new_configuration_id() -> Result<String, String> {
    let mut bytes = [0u8; 16];
    rand::rngs::OsRng
        .try_fill_bytes(&mut bytes)
        .map_err(|error| format!("Could not generate an AI configuration ID: {error}"))?;
    Ok(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
}

#[cfg(test)]
pub(crate) mod tests;
