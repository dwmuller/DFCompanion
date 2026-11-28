use std::{
    fs,
    path::PathBuf,
    sync::{RwLock, RwLockReadGuard, RwLockWriteGuard},
};

use directories::ProjectDirs;
use genai::{adapter::AdapterKind, chat::ReasoningEffort};
use keyring::Entry;
use rand::RngCore;
use serde::{Deserialize, Serialize};
use url::Url;

pub fn project_dir() -> ProjectDirs {
    ProjectDirs::from("org", "DFCompanion", "DFCompanion")
        .expect("Could not locate the per-user project directory.")
}

const CONFIG_FILE_NAME: &str = "ai-configurations.json";
const MAX_NAME_BYTES: usize = 128;
pub(crate) const MAX_MODEL_ID_BYTES: usize = 256;
const MAX_URL_BYTES: usize = 512;
pub const MAX_SYSTEM_TEXT_BYTES: usize = 16 * 1024;
pub const MAX_API_KEY_BYTES: usize = 4_096;
pub const DEFAULT_CONTEXT_WINDOW_TOKENS: u32 = 32_768;
pub const DEFAULT_MAX_OUTPUT_TOKENS: u32 = 8_192;
const MIN_REQUEST_INPUT_TOKENS: u32 = 4_096;

pub(crate) const fn default_context_window_tokens() -> u32 {
    DEFAULT_CONTEXT_WINDOW_TOKENS
}

pub(crate) const fn default_max_output_tokens() -> u32 {
    DEFAULT_MAX_OUTPUT_TOKENS
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TokenBudget {
    pub context_window_tokens: u32,
    pub max_output_tokens: u32,
}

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

pub struct ModelProfileInput<'a> {
    pub name: &'a str,
    pub interaction_method: AdapterKind,
    pub model_id: &'a str,
    pub url: &'a str,
    pub system_text: &'a str,
    pub token_budget: TokenBudget,
    pub reasoning_mode: ReasoningMode,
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

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct AiConfiguration {
    pub id: String,
    pub name: String,
    #[serde(alias = "method", deserialize_with = "deserialize_interaction_method")]
    pub interaction_method: AdapterKind,
    pub model_id: String,
    pub url: String,
    pub system_text: String,
    #[serde(default = "default_context_window_tokens")]
    pub context_window_tokens: u32,
    #[serde(default = "default_max_output_tokens")]
    pub max_output_tokens: u32,
    #[serde(default)]
    pub reasoning_mode: ReasoningMode,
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

#[derive(Clone, Debug, Deserialize, Serialize, Default)]
#[serde(deny_unknown_fields)]
struct ConfigurationFile {
    accounts: Vec<ProviderAccount>,
    configurations: Vec<ModelProfile>,
    active_id: Option<String>,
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
}

/// Persisted model and behavior settings referencing a provider account.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct ModelProfile {
    id: String,
    name: String,
    account_id: String,
    model_id: String,
    system_text: String,
    context_window_tokens: u32,
    max_output_tokens: u32,
    reasoning_mode: ReasoningMode,
}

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
        for configuration in legacy.configurations {
            accounts.push(ProviderAccount {
                id: configuration.id.clone(),
                name: configuration.name.clone(),
                interaction_method: configuration.interaction_method,
                url: configuration.url,
            });
            configurations.push(ModelProfile {
                account_id: configuration.id.clone(),
                id: configuration.id,
                name: configuration.name,
                model_id: configuration.model_id,
                system_text: configuration.system_text,
                context_window_tokens: configuration.context_window_tokens,
                max_output_tokens: configuration.max_output_tokens,
                reasoning_mode: configuration.reasoning_mode,
            });
        }
        Self {
            accounts,
            configurations,
            active_id: legacy.active_id,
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
            system_text: profile.system_text.clone(),
            context_window_tokens: profile.context_window_tokens,
            max_output_tokens: profile.max_output_tokens,
            reasoning_mode: profile.reasoning_mode,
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
}

impl ConfigurationRepository {
    pub fn in_memory() -> Self {
        Self {
            path: None,
            configurations: RwLock::new(ConfigurationFile::default()),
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
        })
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
        let configurations = self.read()?;
        configurations
            .active_id
            .as_deref()
            .map(|id| {
                configurations
                    .configurations
                    .iter()
                    .find(|configuration| configuration.id == id)
                    .ok_or_else(|| "The active AI configuration was not found.".to_owned())
                    .and_then(|profile| configurations.resolved(profile))
            })
            .transpose()
    }

    pub fn create(
        &self,
        name: &str,
        interaction_method: AdapterKind,
        model_id: &str,
        url: &str,
        system_text: &str,
    ) -> Result<AiConfiguration, String> {
        self.create_with_limits(ModelProfileInput {
            name,
            interaction_method,
            model_id,
            url,
            system_text,
            token_budget: TokenBudget {
                context_window_tokens: DEFAULT_CONTEXT_WINDOW_TOKENS,
                max_output_tokens: DEFAULT_MAX_OUTPUT_TOKENS,
            },
            reasoning_mode: ReasoningMode::Default,
        })
    }

    pub fn create_with_limits(
        &self,
        input: ModelProfileInput<'_>,
    ) -> Result<AiConfiguration, String> {
        validate_fields(
            input.interaction_method,
            input.name,
            input.model_id,
            input.url,
            input.system_text,
            input.token_budget,
        )?;
        let mut current = self.write()?;
        ensure_unique_name(&current.configurations, input.name, None)?;
        let id = new_configuration_id()?;
        let account = ProviderAccount {
            id: id.clone(),
            name: input.name.trim().to_owned(),
            interaction_method: input.interaction_method,
            url: normalize_url(input.url)?,
        };
        let configuration = ModelProfile {
            account_id: id.clone(),
            id,
            name: input.name.trim().to_owned(),
            model_id: input.model_id.trim().to_owned(),
            system_text: input.system_text.trim().to_owned(),
            context_window_tokens: input.token_budget.context_window_tokens,
            max_output_tokens: input.token_budget.max_output_tokens,
            reasoning_mode: input.reasoning_mode,
        };
        let mut next = current.clone();
        next.accounts.push(account);
        next.configurations.push(configuration.clone());
        let resolved = next.resolved(&configuration)?;
        self.persist(&next)?;
        *current = next;
        Ok(resolved)
    }

    pub fn update(
        &self,
        id: &str,
        name: &str,
        interaction_method: AdapterKind,
        model_id: &str,
        url: &str,
        system_text: &str,
    ) -> Result<AiConfiguration, String> {
        let existing = self
            .try_get(id)?
            .ok_or_else(|| "AI configuration was not found.".to_owned())?;
        self.update_with_limits(
            id,
            ModelProfileInput {
                name,
                interaction_method,
                model_id,
                url,
                system_text,
                token_budget: existing.token_budget(),
                reasoning_mode: existing.reasoning_mode,
            },
        )
    }

    pub fn update_with_limits(
        &self,
        id: &str,
        input: ModelProfileInput<'_>,
    ) -> Result<AiConfiguration, String> {
        validate_fields(
            input.interaction_method,
            input.name,
            input.model_id,
            input.url,
            input.system_text,
            input.token_budget,
        )?;
        let mut current = self.write()?;
        ensure_unique_name(&current.configurations, input.name, Some(id))?;
        let mut next = current.clone();
        let configuration = next
            .configurations
            .iter_mut()
            .find(|configuration| configuration.id == id)
            .ok_or_else(|| "AI configuration was not found.".to_owned())?;
        configuration.name = input.name.trim().to_owned();
        configuration.model_id = input.model_id.trim().to_owned();
        configuration.system_text = input.system_text.trim().to_owned();
        configuration.context_window_tokens = input.token_budget.context_window_tokens;
        configuration.max_output_tokens = input.token_budget.max_output_tokens;
        configuration.reasoning_mode = input.reasoning_mode;
        let account_id = configuration.account_id.clone();
        let updated = configuration.clone();
        let account = next
            .accounts
            .iter_mut()
            .find(|account| account.id == account_id)
            .ok_or_else(|| "AI model profile refers to a missing provider account.".to_owned())?;
        account.name = input.name.trim().to_owned();
        account.interaction_method = input.interaction_method;
        account.url = normalize_url(input.url)?;
        let resolved = next.resolved(&updated)?;
        self.persist(&next)?;
        *current = next;
        Ok(resolved)
    }

    pub fn delete(&self, id: &str) -> Result<bool, String> {
        let mut current = self.write()?;
        let mut next = current.clone();
        let account_id = next.account_id_for_profile(id)?.to_owned();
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
        if !next
            .configurations
            .iter()
            .any(|profile| profile.account_id == account_id)
        {
            next.accounts.retain(|account| account.id != account_id);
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
        let account_id = self.read()?.account_id_for_profile(id)?.to_owned();
        match credential_entry(&account_id)?.get_password() {
            Ok(_) => Ok(true),
            Err(keyring::Error::NoEntry) => Ok(false),
            Err(_) => Err("The operating system credential vault is unavailable.".to_owned()),
        }
    }

    pub fn get_api_key(&self, id: &str) -> Result<String, String> {
        let account_id = self.read()?.account_id_for_profile(id)?.to_owned();
        match credential_entry(&account_id)?.get_password() {
            Ok(key) => Ok(key),
            Err(keyring::Error::NoEntry) => {
                Err("No API key is saved for this AI configuration.".to_owned())
            }
            Err(_) => Err("The operating system credential vault is unavailable.".to_owned()),
        }
    }

    pub fn save_api_key(&self, id: &str, key: &str) -> Result<(), String> {
        if key.trim().is_empty() {
            return Err("API key cannot be empty.".to_owned());
        }
        if key.len() > MAX_API_KEY_BYTES {
            return Err("API key is too long.".to_owned());
        }
        let account_id = self.read()?.account_id_for_profile(id)?.to_owned();
        credential_entry(&account_id)?
            .set_password(key.trim())
            .map_err(|_| {
                "Could not save the API key to the operating system credential vault.".to_owned()
            })
    }

    pub fn forget_api_key(&self, id: &str) -> Result<(), String> {
        let account_id = self.read()?.account_id_for_profile(id)?.to_owned();
        match credential_entry(&account_id)?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(_) => Err(
                "Could not remove the API key from the operating system credential vault."
                    .to_owned(),
            ),
        }
    }

    fn read(&self) -> Result<RwLockReadGuard<'_, ConfigurationFile>, String> {
        self.configurations
            .read()
            .map_err(|_| "AI configurations are unavailable.".to_owned())
    }

    fn write(&self) -> Result<RwLockWriteGuard<'_, ConfigurationFile>, String> {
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
    }
    let mut ids = std::collections::HashSet::new();
    let mut names = std::collections::HashSet::new();
    let mut profile_account_ids = std::collections::HashSet::new();
    for profile in &file.configurations {
        if profile.id.is_empty() || !ids.insert(profile.id.as_str()) {
            return Err("AI configuration file contains an invalid or duplicate ID.".to_owned());
        }
        if !profile_account_ids.insert(profile.account_id.as_str()) {
            return Err(
                "Sharing a provider account between model profiles is not supported yet."
                    .to_owned(),
            );
        }
        let configuration = file.resolved(profile)?;
        validate_fields(
            configuration.interaction_method,
            &configuration.name,
            &configuration.model_id,
            &configuration.url,
            &configuration.system_text,
            configuration.token_budget(),
        )?;
        if !names.insert(configuration.name.to_lowercase()) {
            return Err("AI configuration file contains duplicate names.".to_owned());
        }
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
    system_text: &str,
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
    if system_text.trim().is_empty() || system_text.trim().len() > MAX_SYSTEM_TEXT_BYTES {
        return Err(format!(
            "System text must contain between 1 and {MAX_SYSTEM_TEXT_BYTES} bytes."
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

pub(crate) fn normalize_url(url: &str) -> Result<String, String> {
    let mut parsed = Url::parse(url.trim()).map_err(|error| format!("Invalid API URL: {error}"))?;
    let local_http = parsed.scheme() == "http"
        && parsed
            .host_str()
            .is_some_and(|host| matches!(host, "localhost" | "127.0.0.1" | "::1" | "[::1]"));
    if parsed.scheme() != "https" && !local_http {
        return Err("API URL must use HTTPS (HTTP is allowed only for localhost).".to_owned());
    }
    if parsed.username() != "" || parsed.password().is_some() {
        return Err("API URL must not contain user information.".to_owned());
    }
    if parsed.query().is_some() || parsed.fragment().is_some() {
        return Err("API URL must not contain a query or fragment.".to_owned());
    }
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

fn ensure_unique_name(
    configurations: &[ModelProfile],
    name: &str,
    except_id: Option<&str>,
) -> Result<(), String> {
    if configurations.iter().any(|configuration| {
        Some(configuration.id.as_str()) != except_id
            && configuration.name.eq_ignore_ascii_case(name.trim())
    }) {
        return Err("An AI configuration with that name already exists.".to_owned());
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

fn credential_entry(id: &str) -> Result<Entry, String> {
    Entry::new("DFCompanion", &format!("ai-configuration-{id}"))
        .map_err(|_| "Could not access the operating system credential vault.".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use genai::adapter::AdapterKind;

    const SYSTEM_TEXT: &str = "Answer carefully.";

    fn create(repository: &ConfigurationRepository, name: &str) -> AiConfiguration {
        repository
            .create(
                name,
                AdapterKind::OpenAI,
                "test-model",
                "https://api.openai.com/v1/",
                SYSTEM_TEXT,
            )
            .unwrap()
    }

    #[test]
    fn supported_interaction_methods_have_labels() {
        assert_eq!(
            supported_interaction_method_label(AdapterKind::OpenAI),
            Some("OpenAI Chat Completions")
        );
        assert_eq!(
            supported_interaction_method_label(AdapterKind::OpenAIResp),
            Some("OpenAI Responses")
        );
        assert_eq!(
            supported_interaction_method_label(AdapterKind::Anthropic),
            Some("Anthropic")
        );
        assert_eq!(
            supported_interaction_method_label(AdapterKind::Gemini),
            None
        );
    }

    #[test]
    fn configuration_crud_tracks_selection_and_rename() {
        let repository = ConfigurationRepository::in_memory();
        let first = create(&repository, "Primary");
        let second = create(&repository, "Secondary");
        repository.set_active(Some(&first.id)).unwrap();

        assert_eq!(repository.active().unwrap().unwrap().id, first.id);
        repository.set_active(Some(&second.id)).unwrap();
        let renamed = repository
            .update(
                &second.id,
                "Renamed",
                AdapterKind::Anthropic,
                "claude-model",
                "https://api.anthropic.com/",
                "Custom system text.",
            )
            .unwrap();
        assert_eq!(renamed.name, "Renamed");
        assert_eq!(renamed.interaction_method, AdapterKind::Anthropic);
        assert!(repository.delete(&second.id).unwrap());
        assert!(repository.active().unwrap().is_none());
        assert_eq!(repository.list().unwrap().0.len(), 1);
    }

    #[test]
    fn configuration_names_and_connection_data_are_validated() {
        let repository = ConfigurationRepository::in_memory();
        create(&repository, "Primary");
        let duplicate = repository.create(
            "primary",
            AdapterKind::Anthropic,
            "model",
            "https://api.anthropic.com/",
            SYSTEM_TEXT,
        );
        assert!(duplicate.unwrap_err().contains("already exists"));

        assert!(normalize_url("http://example.com/v1").is_err());
        assert!(normalize_url("https://user:pass@example.com/v1").is_err());
        assert_eq!(
            normalize_url("https://example.com/v1").unwrap(),
            "https://example.com/v1/"
        );
        assert_eq!(
            normalize_url("https://openrouter.ai/api/v1/responses").unwrap(),
            "https://openrouter.ai/api/v1/"
        );
        assert_eq!(
            normalize_url("https://example.com/v1/chat/completions").unwrap(),
            "https://example.com/v1/"
        );
    }

    #[test]
    fn persisted_configuration_metadata_never_contains_api_keys() {
        let path = std::env::temp_dir().join(format!(
            "dfcompanion-config-test-{}.json",
            std::process::id()
        ));
        let repository = ConfigurationRepository::load(path.clone()).unwrap();
        let configuration = create(&repository, "Primary");
        repository
            .update(
                &configuration.id,
                "Updated",
                AdapterKind::OpenAIResp,
                "gpt-test",
                "https://api.openai.com/v1/",
                "Updated system text.",
            )
            .unwrap();
        let contents = fs::read_to_string(&path).unwrap();

        assert!(contents.contains(&configuration.id));
        assert!(contents.contains("Updated"));
        assert!(contents.contains("system_text"));
        assert!(!contents.contains("api_key"));
        assert!(!contents.contains("secret"));

        fs::remove_file(path).unwrap();
    }

    #[test]
    fn should_supply_default_token_budgets_when_loading_older_configuration() {
        let legacy: LegacyConfigurationFile = serde_json::from_value(serde_json::json!({
            "configurations": [{
                "id": "old",
                "name": "Older profile",
                "interaction_method": "OpenAI",
                "model_id": "gpt-test",
                "url": "https://api.openai.com/v1/",
                "system_text": "Answer carefully."
            }],
            "active_id": "old"
        }))
        .unwrap();

        let file = ConfigurationFile::from(legacy);
        let configuration = file.resolved(&file.configurations[0]).unwrap();
        assert_eq!(
            (
                configuration.context_window_tokens,
                configuration.max_output_tokens,
                configuration.input_token_budget()
            ),
            (
                DEFAULT_CONTEXT_WINDOW_TOKENS,
                DEFAULT_MAX_OUTPUT_TOKENS,
                (DEFAULT_CONTEXT_WINDOW_TOKENS - DEFAULT_MAX_OUTPUT_TOKENS) as usize
            )
        );
    }

    #[test]
    fn should_preserve_credential_identity_when_splitting_legacy_profiles() {
        let legacy: LegacyConfigurationFile = serde_json::from_value(serde_json::json!({
            "configurations": [{
                "id": "existing",
                "name": "DeepSeek",
                "interaction_method": "Anthropic",
                "model_id": "deepseek-flash",
                "url": "https://api.deepseek.com/anthropic",
                "system_text": "Answer carefully."
            }],
            "active_id": "existing"
        }))
        .unwrap();
        let file = ConfigurationFile::from(legacy);

        assert_eq!(file.account_id_for_profile("existing").unwrap(), "existing");
        assert_eq!(file.active_id.as_deref(), Some("existing"));
        let resolved = file.resolved(&file.configurations[0]).unwrap();
        assert_eq!(resolved.interaction_method, AdapterKind::Anthropic);
        assert_eq!(resolved.model_id, "deepseek-flash");
        assert_eq!(resolved.url, "https://api.deepseek.com/anthropic");
    }

    #[test]
    fn should_persist_split_accounts_when_an_existing_profile_is_saved() {
        let path = std::env::temp_dir().join(format!(
            "dfcompanion-config-split-test-{}.json",
            std::process::id()
        ));
        let legacy = serde_json::json!({
            "configurations": [{
                "id": "existing",
                "name": "DeepSeek",
                "interaction_method": "Anthropic",
                "model_id": "deepseek-flash",
                "url": "https://api.deepseek.com/anthropic",
                "system_text": "Answer carefully."
            }],
            "active_id": "existing"
        });
        fs::write(&path, serde_json::to_vec(&legacy).unwrap()).unwrap();

        let repository = ConfigurationRepository::load(path.clone()).unwrap();
        repository.set_active(Some("existing")).unwrap();
        let persisted: serde_json::Value =
            serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        let reloaded = ConfigurationRepository::load(path.clone()).unwrap();
        let active = reloaded.active().unwrap().unwrap();

        assert_eq!(persisted["accounts"][0]["id"], "existing");
        assert_eq!(persisted["configurations"][0]["account_id"], "existing");
        assert!(persisted["configurations"][0].get("url").is_none());
        assert_eq!(active.interaction_method, AdapterKind::Anthropic);
        assert_eq!(active.model_id, "deepseek-flash");
        assert_eq!(active.url, "https://api.deepseek.com/anthropic");
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn should_reject_a_model_profile_with_a_missing_provider_account() {
        let legacy: LegacyConfigurationFile = serde_json::from_value(serde_json::json!({
            "configurations": [{
                "id": "existing",
                "name": "Test",
                "interaction_method": "OpenAI",
                "model_id": "model",
                "url": "https://api.openai.com/v1/",
                "system_text": "Answer carefully."
            }],
            "active_id": null
        }))
        .unwrap();
        let mut file = ConfigurationFile::from(legacy);
        file.accounts.clear();

        assert!(validate_file(&file)
            .unwrap_err()
            .contains("missing provider account"));
    }

    #[test]
    fn should_reject_shared_accounts_until_profile_management_supports_them() {
        let legacy: LegacyConfigurationFile = serde_json::from_value(serde_json::json!({
            "configurations": [{
                "id": "existing",
                "name": "First",
                "interaction_method": "OpenAI",
                "model_id": "model",
                "url": "https://api.openai.com/v1/",
                "system_text": "Answer carefully."
            }],
            "active_id": null
        }))
        .unwrap();
        let mut file = ConfigurationFile::from(legacy);
        let mut second = file.configurations[0].clone();
        second.id = "second".to_owned();
        second.name = "Second".to_owned();
        file.configurations.push(second);

        assert!(validate_file(&file)
            .unwrap_err()
            .contains("Sharing a provider account"));
    }

    #[test]
    fn should_reject_token_budgets_when_output_consumes_too_much_context() {
        let repository = ConfigurationRepository::in_memory();
        let result = repository.create_with_limits(ModelProfileInput {
            name: "Too small",
            interaction_method: AdapterKind::OpenAI,
            model_id: "model",
            url: "https://api.openai.com/v1/",
            system_text: SYSTEM_TEXT,
            token_budget: TokenBudget {
                context_window_tokens: 11_999,
                max_output_tokens: 8_000,
            },
            reasoning_mode: ReasoningMode::Default,
        });

        assert!(result.is_err());
    }

    #[test]
    fn reasoning_modes_should_round_trip_and_map_to_genai_effort() {
        assert!(ReasoningMode::from_name("default")
            .unwrap()
            .effort()
            .is_none());
        assert!(matches!(
            ReasoningMode::from_name("off").unwrap().effort(),
            Some(ReasoningEffort::Zero)
        ));
        assert!(matches!(
            ReasoningMode::from_name("high").unwrap().effort(),
            Some(ReasoningEffort::High)
        ));
        assert!(matches!(
            ReasoningMode::Default.compaction_effort(),
            ReasoningEffort::Low
        ));
    }

    #[test]
    fn deleting_an_inactive_configuration_preserves_active_selection() {
        let repository = ConfigurationRepository::in_memory();
        let first = create(&repository, "First");
        let second = create(&repository, "Second");
        repository.set_active(Some(&first.id)).unwrap();

        assert!(!repository.delete(&second.id).unwrap());
        assert_eq!(repository.active().unwrap().unwrap().id, first.id);
    }

    #[test]
    fn supported_interaction_method_names_round_trip() {
        for adapter in supported_interaction_methods() {
            assert_eq!(
                supported_interaction_method_from_name(adapter.name),
                Some(adapter.kind),
                "interaction method {} did not round-trip",
                adapter.name
            );
            assert_eq!(
                supported_interaction_method_name(adapter.kind),
                Some(adapter.name),
                "interaction method {:?} did not round-trip",
                adapter.kind
            );
        }
    }
}
