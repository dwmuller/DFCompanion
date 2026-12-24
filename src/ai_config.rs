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
#[cfg(not(test))]
use keyring::Entry;
use rand::RngCore;
use serde::{Deserialize, Serialize};
use url::Url;

mod credentials;
mod management;
pub(crate) use management::{
    ManagementDraft, ManagementKind, ManagementRows, ManagementSnapshot, PersonaDraft,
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
    accounts: Vec<ProviderAccount>,
    configurations: Vec<ModelProfile>,
    active_id: Option<String>,
    #[serde(default)]
    personas: Vec<Persona>,
    #[serde(default)]
    active_persona_id: Option<String>,
}

/// Persisted connection details; credentials remain in the OS vault under `id`.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct ProviderAccount {
    id: String,
    name: String,
    #[serde(deserialize_with = "deserialize_interaction_method")]
    interaction_method: AdapterKind,
    url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    discovery: Option<DiscoveryOverride>,
}

/// Persisted account-level model-list override, exposed in the configuration UI.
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

/// In-memory account summary for the management UI; never contains a credential.
#[derive(Clone, Debug)]
pub struct ProviderAccountSummary {
    pub id: String,
    pub name: String,
    pub interaction_method: AdapterKind,
    pub url: String,
    pub profile_count: usize,
    pub api_key_saved: bool,
    pub discovery: Option<DiscoveryOverride>,
}

/// Persisted model and behavior settings referencing a provider account; rendered in profile forms.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct ModelProfile {
    id: String,
    name: String,
    account_id: String,
    model_id: String,
    context_window_tokens: u32,
    max_output_tokens: u32,
    reasoning_mode: ReasoningMode,
    #[serde(default, skip_serializing_if = "ModelPricing::is_empty")]
    pricing: ModelPricing,
}

/// Legacy profile fields accepted only during conversion; old system text moves into a Persona.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StoredModelProfile {
    id: String,
    name: String,
    account_id: String,
    model_id: String,
    #[serde(default, rename = "system_text")]
    legacy_persona_text: String,
    #[serde(default = "default_context_window_tokens")]
    context_window_tokens: u32,
    #[serde(default = "default_max_output_tokens")]
    max_output_tokens: u32,
    #[serde(default)]
    reasoning_mode: ReasoningMode,
    #[serde(default)]
    pricing: ModelPricing,
}

/// Legacy account/profile representation accepted only during conversion.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StoredConfigurationFile {
    accounts: Vec<ProviderAccount>,
    configurations: Vec<StoredModelProfile>,
    active_id: Option<String>,
    #[serde(default)]
    personas: Option<Vec<Persona>>,
    #[serde(default)]
    active_persona_id: Option<String>,
}

impl StoredConfigurationFile {
    fn into_current(self) -> ConfigurationFile {
        let legacy_profiles = self.personas.is_none();
        let mut personas = self.personas.unwrap_or_default();
        let mut active_persona_id = self.active_persona_id;
        let active_id = self.active_id.clone();
        let configurations = self
            .configurations
            .into_iter()
            .map(|profile| {
                if !profile.legacy_persona_text.trim().is_empty() && legacy_profiles {
                    let id = format!("legacy-{}", profile.id);
                    if active_id.as_deref() == Some(&profile.id) {
                        active_persona_id = Some(id.clone());
                    }
                    personas.push(Persona {
                        id,
                        name: profile.name.clone(),
                        persona_text: profile.legacy_persona_text,
                    });
                }
                ModelProfile {
                    id: profile.id,
                    name: profile.name,
                    account_id: profile.account_id,
                    model_id: profile.model_id,
                    context_window_tokens: profile.context_window_tokens,
                    max_output_tokens: profile.max_output_tokens,
                    reasoning_mode: profile.reasoning_mode,
                    pricing: profile.pricing,
                }
            })
            .collect();
        ConfigurationFile {
            accounts: self.accounts,
            configurations,
            active_id: self.active_id,
            personas,
            active_persona_id,
        }
    }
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
        let mut accounts = Vec::with_capacity(legacy.configurations.len());
        let mut configurations = Vec::with_capacity(legacy.configurations.len());
        let mut personas = Vec::with_capacity(legacy.configurations.len());
        let mut active_persona_id = None;
        for configuration in legacy.configurations {
            let persona_id = format!("legacy-{}", configuration.id);
            if legacy.active_id.as_deref() == Some(&configuration.id) {
                active_persona_id = Some(persona_id.clone());
            }
            accounts.push(ProviderAccount {
                id: configuration.id.clone(),
                name: configuration.name.clone(),
                interaction_method: configuration.interaction_method,
                url: configuration.url,
                discovery: None,
            });
            configurations.push(ModelProfile {
                account_id: configuration.id.clone(),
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
            accounts,
            configurations,
            active_id: legacy.active_id,
            personas,
            active_persona_id,
        }
    }
}

impl ConfigurationFile {
    fn resolved(&self, profile: &ModelProfile) -> Result<AiConfiguration, String> {
        let account = self
            .accounts
            .iter()
            .find(|account| account.id == profile.account_id)
            .ok_or_else(|| "AI model profile refers to a missing provider account.".to_owned())?;
        Ok(AiConfiguration {
            id: profile.id.clone(),
            name: profile.name.clone(),
            interaction_method: account.interaction_method,
            model_id: profile.model_id.clone(),
            url: account.url.clone(),
            persona_text: String::new(),
            context_window_tokens: profile.context_window_tokens,
            max_output_tokens: profile.max_output_tokens,
            reasoning_mode: profile.reasoning_mode,
            pricing: profile.pricing,
        })
    }

    fn account_id_for_profile(&self, id: &str) -> Result<&str, String> {
        self.configurations
            .iter()
            .find(|profile| profile.id == id)
            .map(|profile| profile.account_id.as_str())
            .ok_or_else(|| "AI configuration was not found.".to_owned())
    }
}

pub struct ConfigurationRepository {
    path: Option<PathBuf>,
    configurations: RwLock<ConfigurationFile>,
    vault: Box<dyn CredentialVault>,
    read_only: bool,
}

/// Non-secret vault identity and its optional association with a saved account.
pub(crate) struct CredentialSummary {
    pub id: String,
    pub account_name: Option<String>,
    pub saved: bool,
}

trait CredentialVault: Send + Sync {
    fn list(&self) -> Result<Vec<String>, String>;
    fn get(&self, id: &str) -> Result<Option<String>, String>;
    fn save(&self, id: &str, key: &str) -> Result<(), String>;
    fn forget(&self, id: &str) -> Result<(), String>;
}

#[cfg(not(test))]
struct OsCredentialVault;

#[cfg(not(test))]
impl CredentialVault for OsCredentialVault {
    fn list(&self) -> Result<Vec<String>, String> {
        credentials::list()
    }

    fn get(&self, id: &str) -> Result<Option<String>, String> {
        match credential_entry(id)?.get_password() {
            Ok(key) => Ok(Some(key)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(_) => Err("The operating system credential vault is unavailable.".to_owned()),
        }
    }

    fn save(&self, id: &str, key: &str) -> Result<(), String> {
        credential_entry(id)?.set_password(key).map_err(|_| {
            "Could not save the API key to the operating system credential vault.".to_owned()
        })
    }

    fn forget(&self, id: &str) -> Result<(), String> {
        match credential_entry(id)?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(_) => Err(
                "Could not remove the API key from the operating system credential vault."
                    .to_owned(),
            ),
        }
    }
}

#[cfg(not(test))]
fn default_vault() -> Box<dyn CredentialVault> {
    Box::new(OsCredentialVault)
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
                if value.get("accounts").is_some() {
                    serde_json::from_value::<StoredConfigurationFile>(value)
                        .map(StoredConfigurationFile::into_current)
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
        let profiles = configurations
            .configurations
            .iter()
            .map(|profile| configurations.resolved(profile))
            .collect::<Result<Vec<_>, _>>()?;
        Ok((profiles, configurations.active_id.clone()))
    }

    pub fn list_personas(&self) -> Result<(Vec<PersonaSummary>, Option<String>), String> {
        let current = self.read()?;
        let mut personas = vec![PersonaSummary {
            id: DEFAULT_PERSONA_ID.to_owned(),
            name: "None".to_owned(),
            persona_text: String::new(),
            built_in: true,
        }];
        personas.extend(current.personas.iter().map(|persona| PersonaSummary {
            id: persona.id.clone(),
            name: persona.name.clone(),
            persona_text: persona.persona_text.clone(),
            built_in: false,
        }));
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

    pub fn list_accounts(&self) -> Result<Vec<ProviderAccountSummary>, String> {
        static NEXT_LISTING: AtomicU64 = AtomicU64::new(1);
        let _span = tracing::debug_span!(
            target: "dfcompanion::account_timing",
            "account_listing",
            listing = NEXT_LISTING.fetch_add(1, Ordering::Relaxed)
        )
        .entered();
        let started = Instant::now();
        let lock_started = Instant::now();
        let current = self.read();
        tracing::debug!(
            target: "dfcompanion::account_timing",
            elapsed_ms = lock_started.elapsed().as_secs_f64() * 1000.0,
            success = current.is_ok(),
            "configuration read lock"
        );
        let result = (|| {
            let current = current?;
            current
                .accounts
                .iter()
                .enumerate()
                .map(|(index, account)| {
                    let lookup_started = Instant::now();
                    let key = self.vault.get(&account.id);
                    tracing::debug!(
                        target: "dfcompanion::account_timing",
                        ordinal = index + 1,
                        elapsed_ms = lookup_started.elapsed().as_secs_f64() * 1000.0,
                        success = key.is_ok(),
                        "credential vault lookup"
                    );
                    Ok(ProviderAccountSummary {
                        id: account.id.clone(),
                        name: account.name.clone(),
                        interaction_method: account.interaction_method,
                        url: account.url.clone(),
                        profile_count: current
                            .configurations
                            .iter()
                            .filter(|profile| profile.account_id == account.id)
                            .count(),
                        api_key_saved: key?.is_some(),
                        discovery: account.discovery.clone(),
                    })
                })
                .collect::<Result<Vec<_>, String>>()
        })();
        tracing::debug!(
            target: "dfcompanion::account_timing",
            elapsed_ms = started.elapsed().as_secs_f64() * 1000.0,
            success = result.is_ok(),
            "account listing complete"
        );
        result
    }

    pub fn create_account(
        &self,
        name: &str,
        interaction_method: AdapterKind,
        url: &str,
    ) -> Result<String, String> {
        validate_account_fields(name, interaction_method, url)?;
        let mut current = self.write()?;
        ensure_unique_account_name(&current.accounts, name, None)?;
        let mut next = current.clone();
        let id = new_configuration_id()?;
        next.accounts.push(ProviderAccount {
            id: id.clone(),
            name: name.trim().to_owned(),
            interaction_method,
            url: normalize_url(url)?,
            discovery: None,
        });
        self.persist(&next)?;
        *current = next;
        Ok(id)
    }

    /// Deletes an unused account; its credential remains available in API key management.
    pub fn delete_account(&self, id: &str) -> Result<(), String> {
        let mut current = self.write()?;
        if !current.accounts.iter().any(|account| account.id == id) {
            return Err("Provider account was not found.".to_owned());
        }
        if current
            .configurations
            .iter()
            .any(|profile| profile.account_id == id)
        {
            return Err(
                "Remove all model profiles using this account before deleting it.".to_owned(),
            );
        }
        let mut next = current.clone();
        next.accounts.retain(|account| account.id != id);
        self.persist(&next)?;
        *current = next;
        Ok(())
    }

    pub fn create_model_for_account_with_settings(
        &self,
        account_id: &str,
        input: ModelSettingsInput<'_>,
    ) -> Result<AiConfiguration, String> {
        let mut current = self.write()?;
        let account = current
            .accounts
            .iter()
            .find(|account| account.id == account_id)
            .ok_or_else(|| "Provider account was not found.".to_owned())?;
        validate_fields(
            account.interaction_method,
            input.name,
            input.model_id,
            &account.url,
            input.token_budget,
        )?;
        input.pricing.validate()?;
        ensure_unique_name(&current.configurations, input.name, None)?;
        let profile = ModelProfile {
            id: new_configuration_id()?,
            account_id: account_id.to_owned(),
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
        let account_id = self.create_account(name, interaction_method, url)?;
        let mut profile = tests::create_model_for_account(self, &account_id, name, model_id)?;
        self.set_active(Some(&profile.id))?;
        let persona_id = self.create_persona(&format!("{name} Persona"), persona_text)?;
        self.set_active_persona(Some(&persona_id))?;
        profile.persona_text = persona_text.to_owned();
        Ok(profile)
    }

    /// Creates a model profile that shares an existing profile's account and key.
    pub fn create_with_shared_account(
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

    /// Updates model settings without changing the associated account connection.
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
        next.account_id_for_profile(id)?;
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
        let account_id = current.account_id_for_profile(id)?;
        Ok(self.vault.get(account_id)?.is_some())
    }

    #[cfg(test)]
    pub fn discovery_override_for_profile(
        &self,
        id: &str,
    ) -> Result<Option<DiscoveryOverride>, String> {
        let current = self.read()?;
        let account_id = current.account_id_for_profile(id)?;
        let account = current
            .accounts
            .iter()
            .find(|account| account.id == account_id)
            .ok_or_else(|| "AI model profile refers to a missing provider account.".to_owned())?;
        Ok(account.discovery.clone())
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
        let account_id = self.read()?.account_id_for_profile(id)?.to_owned();
        tests::set_account_discovery_override(
            self,
            &account_id,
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
        let account_id = current.account_id_for_profile(id)?;
        let account = current
            .accounts
            .iter()
            .find(|account| account.id == account_id)
            .ok_or_else(|| "AI model profile refers to a missing provider account.".to_owned())?;
        if account.interaction_method != method
            || normalize_url(&account.url)? != normalize_url(url)?
        {
            return Err(
                "The saved connection differs from the requested connection. Save changes or retry before using the API key."
                    .to_owned(),
            );
        }
        self.discovery_target(account)
    }

    /// Captures an account's current chat method, discovery route and vault key.
    pub fn discovery_target_for_account(
        &self,
        id: &str,
    ) -> Result<(AdapterKind, DiscoveryTarget), String> {
        let current = self.read()?;
        let account = current
            .accounts
            .iter()
            .find(|account| account.id == id)
            .ok_or_else(|| "Provider account was not found.".to_owned())?;
        Ok((account.interaction_method, self.discovery_target(account)?))
    }

    /// The caller holds the configuration lock while reading the account and key.
    fn discovery_target(&self, account: &ProviderAccount) -> Result<DiscoveryTarget, String> {
        let (protocol, url, custom) = match &account.discovery {
            Some(discovery) => (discovery.protocol, discovery.url.clone(), true),
            None => (
                account.interaction_method,
                normalize_url(&account.url)?,
                false,
            ),
        };
        Ok(DiscoveryTarget {
            protocol,
            url,
            custom,
            key: self.vault.get(&account.id)?,
        })
    }

    /// Reads a key only if the requested connection still matches the saved account.
    pub fn api_key_for_connection(
        &self,
        id: &str,
        method: AdapterKind,
        url: &str,
    ) -> Result<Option<String>, String> {
        let current = self.read()?;
        let account_id = current.account_id_for_profile(id)?;
        let account = current
            .accounts
            .iter()
            .find(|account| account.id == account_id)
            .ok_or_else(|| "AI model profile refers to a missing provider account.".to_owned())?;
        if account.interaction_method != method
            || normalize_url(&account.url)? != normalize_url(url)?
        {
            return Err(
                "The saved connection differs from the requested connection. Save changes or retry before using the API key."
                    .to_owned(),
            );
        }
        self.vault.get(account_id)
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
        let account_id = current.account_id_for_profile(id)?;
        self.vault.save(account_id, key.trim())
    }

    pub fn save_account_api_key(&self, id: &str, key: &str) -> Result<(), String> {
        validate_api_key(key)?;
        let current = self.write()?;
        if !current.accounts.iter().any(|account| account.id == id) {
            return Err("Provider account was not found.".to_owned());
        }
        self.vault.save(id, key.trim())
    }

    pub fn forget_account_api_key(&self, id: &str) -> Result<(), String> {
        let current = self.write()?;
        if !current.accounts.iter().any(|account| account.id == id)
            && !self.vault.list()?.iter().any(|credential| credential == id)
        {
            return Err("DFCompanion API key was not found.".to_owned());
        }
        self.vault.forget(id)
    }

    /// Lists saved keys and accounts without keys, without reading any secret values.
    pub(crate) fn list_credentials(&self) -> Result<Vec<CredentialSummary>, String> {
        let current = self.read()?;
        let mut saved = self.vault.list()?;
        let mut entries = Vec::new();
        for account in &current.accounts {
            let present = saved.iter().any(|id| id == &account.id);
            saved.retain(|id| id != &account.id);
            entries.push(CredentialSummary {
                id: account.id.clone(),
                account_name: Some(account.name.clone()),
                saved: present,
            });
        }
        entries.extend(saved.into_iter().map(|id| CredentialSummary {
            id,
            account_name: None,
            saved: true,
        }));
        Ok(entries)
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
    let mut account_ids = std::collections::HashSet::new();
    for account in &file.accounts {
        if account.id.is_empty() || !account_ids.insert(account.id.as_str()) {
            return Err(
                "AI configuration file contains an invalid or duplicate account ID.".to_owned(),
            );
        }
        if account.name.trim().is_empty() || account.name.trim().len() > MAX_NAME_BYTES {
            return Err("AI configuration file contains an invalid account name.".to_owned());
        }
        if !is_supported_interaction_method(account.interaction_method) {
            return Err("Unsupported AI interaction method.".to_owned());
        }
        normalize_url(&account.url)?;
        if let Some(discovery) = &account.discovery {
            if !matches!(
                discovery.protocol,
                AdapterKind::OpenAI | AdapterKind::Anthropic
            ) {
                return Err("Unsupported model-list protocol.".to_owned());
            }
            let url = normalize_discovery_url(&discovery.url)?;
            let chat_origin = url_origin(&account.url)?;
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

fn apply_account_connection(
    file: &mut ConfigurationFile,
    id: &str,
    name: &str,
    interaction_method: AdapterKind,
    url: &str,
    confirm_connection_change: bool,
    expected_connection: Option<(AdapterKind, &str)>,
) -> Result<(), String> {
    validate_account_fields(name, interaction_method, url)?;
    ensure_unique_account_name(&file.accounts, name, Some(id))?;
    let account = file
        .accounts
        .iter_mut()
        .find(|account| account.id == id)
        .ok_or_else(|| "Provider account was not found.".to_owned())?;
    if let Some((method, url)) = expected_connection {
        if account.interaction_method != method
            || normalize_url(&account.url)? != normalize_url(url)?
        {
            return Err("The provider connection changed while this form was open. Reload the form before saving.".to_owned());
        }
    }
    let normalized_url = normalize_url(url)?;
    if account.discovery.is_some() && url_origin(&account.url)? != url_origin(&normalized_url)? {
        return Err(
            "Remove the custom model-list endpoint before changing the chat service origin."
                .to_owned(),
        );
    }
    if (account.interaction_method != interaction_method
        || normalize_url(&account.url)? != normalized_url)
        && !confirm_connection_change
    {
        return Err("Confirm that changing the connection affects its profiles and may send the saved key to the new URL.".to_owned());
    }
    account.name = name.trim().to_owned();
    account.interaction_method = interaction_method;
    account.url = normalized_url;
    Ok(())
}

fn apply_account_discovery(
    file: &mut ConfigurationFile,
    account_id: &str,
    url: &str,
    protocol: Option<AdapterKind>,
    confirm_external: bool,
    confirm_shared: bool,
    expected_connection: Option<(AdapterKind, &str)>,
) -> Result<(), String> {
    let account = file
        .accounts
        .iter()
        .find(|account| account.id == account_id)
        .ok_or_else(|| "Provider account was not found.".to_owned())?;
    if let Some((method, expected_url)) = expected_connection {
        if account.interaction_method != method
            || normalize_url(&account.url)? != normalize_url(expected_url)?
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
        let chat_origin = url_origin(&account.url)?;
        let discovery_origin = url_origin(&url)?;
        let external = discovery_origin != chat_origin;
        if external && !confirm_external {
            return Err("Confirm that the account's API key may be sent to the different model-list origin.".to_owned());
        }
        Some(DiscoveryOverride {
            url,
            protocol,
            approved_chat_origin: external.then_some(chat_origin),
            approved_discovery_origin: external.then_some(discovery_origin),
        })
    };
    if discovery != account.discovery
        && file
            .configurations
            .iter()
            .filter(|profile| profile.account_id == account_id)
            .count()
            > 1
        && !confirm_shared
    {
        return Err(
            "Confirm that changing model discovery affects every profile sharing this account."
                .to_owned(),
        );
    }
    file.accounts
        .iter_mut()
        .find(|account| account.id == account_id)
        .ok_or_else(|| "Provider account was not found.".to_owned())?
        .discovery = discovery;
    Ok(())
}

fn validate_account_fields(name: &str, method: AdapterKind, url: &str) -> Result<(), String> {
    if name.trim().is_empty() || name.trim().len() > MAX_NAME_BYTES {
        return Err(format!(
            "Account name must contain between 1 and {MAX_NAME_BYTES} bytes."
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

fn normalize_discovery_url(url: &str) -> Result<String, String> {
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

fn ensure_unique_account_name(
    accounts: &[ProviderAccount],
    name: &str,
    except_id: Option<&str>,
) -> Result<(), String> {
    if accounts.iter().any(|account| {
        Some(account.id.as_str()) != except_id && account.name.eq_ignore_ascii_case(name.trim())
    }) {
        return Err(format!(
            "A provider account named \"{}\" already exists.",
            name.trim()
        ));
    }
    Ok(())
}

fn new_configuration_id() -> Result<String, String> {
    let mut bytes = [0u8; 16];
    rand::rngs::OsRng
        .try_fill_bytes(&mut bytes)
        .map_err(|error| format!("Could not generate an AI configuration ID: {error}"))?;
    Ok(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
}

#[cfg(not(test))]
fn credential_entry(id: &str) -> Result<Entry, String> {
    Entry::new("DFCompanion", &format!("ai-configuration-{id}"))
        .map_err(|_| "Could not access the operating system credential vault.".to_owned())
}

#[cfg(test)]
pub(crate) mod tests;
