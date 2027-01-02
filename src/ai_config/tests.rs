use super::*;
use genai::adapter::AdapterKind;
use std::{collections::HashMap, sync::Mutex};

pub(crate) fn update_provider(
    repository: &ConfigurationRepository,
    id: &str,
    name: &str,
    interaction_method: AdapterKind,
    url: &str,
    confirm_connection_change: bool,
    expected_connection: Option<(AdapterKind, &str)>,
) -> Result<(), String> {
    let mut current = repository.write()?;
    let mut next = current.clone();
    apply_provider_connection(
        &mut next,
        id,
        name,
        interaction_method,
        url,
        confirm_connection_change,
        expected_connection,
    )?;
    repository.persist(&next)?;
    *current = next;
    Ok(())
}

pub(crate) fn create_model_for_provider(
    repository: &ConfigurationRepository,
    provider_id: &str,
    name: &str,
    model_id: &str,
) -> Result<AiConfiguration, String> {
    repository.create_model_for_provider_with_settings(
        provider_id,
        ModelSettingsInput {
            name,
            model_id,
            token_budget: TokenBudget {
                context_window_tokens: DEFAULT_CONTEXT_WINDOW_TOKENS,
                max_output_tokens: DEFAULT_MAX_OUTPUT_TOKENS,
            },
            reasoning_mode: ReasoningMode::Default,
            pricing: ModelPricing::default(),
        },
    )
}

pub(crate) fn set_provider_discovery_override(
    repository: &ConfigurationRepository,
    provider_id: &str,
    url: &str,
    protocol: Option<AdapterKind>,
    confirm_external: bool,
    confirm_shared: bool,
    expected_connection: Option<(AdapterKind, &str)>,
) -> Result<(), String> {
    let mut current = repository.write()?;
    let mut next = current.clone();
    apply_provider_discovery(
        &mut next,
        provider_id,
        url,
        protocol,
        confirm_external,
        confirm_shared,
        expected_connection,
    )?;
    repository.persist(&next)?;
    *current = next;
    Ok(())
}

#[test]
fn should_allow_an_existing_custom_none_persona_to_be_edited() {
    let personas = [Persona {
        id: "custom".to_owned(),
        name: "None".to_owned(),
        persona_text: "Existing instructions".to_owned(),
    }];
    assert!(ensure_unique_persona_name(&personas, "None", Some("custom")).is_ok());
    assert!(ensure_unique_persona_name(&personas, "None", None).is_err());
}

const PERSONA_TEXT: &str = "Answer carefully.";

#[derive(Default)]
pub(super) struct TestVault(Mutex<HashMap<String, (String, String)>>);

impl CredentialVault for TestVault {
    fn list(&self) -> Result<Vec<SavedKey>, String> {
        let saved = self.0.lock().unwrap();
        Ok(saved
            .iter()
            .map(|(id, (name, _))| SavedKey {
                id: id.clone(),
                provider_name: Some(name.clone()),
            })
            .collect())
    }

    fn get(&self, id: &str) -> Result<Option<String>, String> {
        Ok(self.0.lock().unwrap().get(id).map(|(_, key)| key.clone()))
    }

    fn save(&self, id: &str, provider_name: &str, key: &str) -> Result<(), String> {
        let saved = (provider_name.to_owned(), key.to_owned());
        self.0.lock().unwrap().insert(id.to_owned(), saved);
        Ok(())
    }

    fn rename(&self, id: &str, provider_name: &str) -> Result<(), String> {
        if let Some((name, _)) = self.0.lock().unwrap().get_mut(id) {
            *name = provider_name.to_owned();
        }
        Ok(())
    }

    fn forget(&self, id: &str) -> Result<(), String> {
        self.0.lock().unwrap().remove(id);
        Ok(())
    }
}

fn test_repository() -> ConfigurationRepository {
    ConfigurationRepository::in_memory()
}

#[test]
fn should_reject_configuration_and_vault_changes_in_read_only_mode() {
    let mut repository = test_repository();
    let profile = create(&repository, "First");
    let provider_id = provider_id(&repository, &profile);
    repository
        .save_provider_api_key(&provider_id, "original-key")
        .unwrap();
    repository.set_read_only();
    assert!(repository.set_active(Some(&profile.id)).is_err());
    assert!(repository
        .save_provider_api_key(&provider_id, "replacement")
        .is_err());
    assert!(repository.forget_provider_api_key(&provider_id).is_err());
    assert_eq!(
        repository.vault.get(&provider_id).unwrap().as_deref(),
        Some("original-key")
    );
}

#[test]
fn should_isolate_credentials_between_in_memory_repositories() {
    let first = ConfigurationRepository::in_memory();
    let second = ConfigurationRepository::in_memory();

    first
        .vault
        .save("provider", "Old provider", "test-key")
        .unwrap();
    assert_eq!(
        first.vault.get("provider").unwrap().as_deref(),
        Some("test-key")
    );
    assert_eq!(second.vault.get("provider").unwrap(), None);
    first.vault.forget("provider").unwrap();
    assert_eq!(first.vault.get("provider").unwrap(), None);
}

#[test]
fn should_isolate_credentials_between_loaded_repositories() {
    let path = std::env::temp_dir().join(format!(
        "dfcompanion-vault-test-{}.json",
        new_configuration_id().unwrap()
    ));
    let first = ConfigurationRepository::load(path.clone()).unwrap();
    let second = ConfigurationRepository::load(path).unwrap();

    first
        .vault
        .save("provider", "Old provider", "test-key")
        .unwrap();
    assert_eq!(
        first.vault.get("provider").unwrap().as_deref(),
        Some("test-key")
    );
    assert_eq!(second.vault.get("provider").unwrap(), None);
}

fn create(repository: &ConfigurationRepository, name: &str) -> AiConfiguration {
    repository
        .create(
            name,
            AdapterKind::OpenAI,
            "test-model",
            "https://api.openai.com/v1/",
            PERSONA_TEXT,
        )
        .unwrap()
}

fn provider_id(repository: &ConfigurationRepository, profile: &AiConfiguration) -> String {
    repository
        .read()
        .unwrap()
        .provider_id_for_profile(&profile.id)
        .unwrap()
        .to_owned()
}

#[test]
fn should_list_providers_personas_and_model_profiles_alphabetically() {
    let repository = test_repository();
    create(&repository, "Zeta");
    create(&repository, "alpha");
    create(&repository, "Beta");

    let (models, _) = repository.list().unwrap();
    assert_eq!(
        models
            .iter()
            .map(|model| model.name.as_str())
            .collect::<Vec<_>>(),
        ["alpha", "Beta", "Zeta"]
    );
    assert_eq!(
        repository
            .list_providers()
            .unwrap()
            .iter()
            .map(|provider| provider.name.as_str())
            .collect::<Vec<_>>(),
        ["alpha", "Beta", "Zeta"]
    );
    let (personas, _) = repository.list_personas().unwrap();
    assert!(personas[0].built_in);
    assert_eq!(
        personas
            .iter()
            .map(|persona| persona.name.as_str())
            .collect::<Vec<_>>(),
        ["None", "alpha Persona", "Beta Persona", "Zeta Persona"]
    );
}

#[test]
fn should_present_management_rows_and_snapshot_providers_alphabetically() {
    let repository = test_repository();
    let zeta = repository
        .create_provider("Zeta", AdapterKind::OpenAI, "https://zeta.example/")
        .unwrap();
    let alpha = repository
        .create_provider("alpha", AdapterKind::OpenAI, "https://alpha.example/")
        .unwrap();
    let beta = repository
        .create_provider("Beta", AdapterKind::OpenAI, "https://beta.example/")
        .unwrap();
    for (provider, name) in [
        (&zeta, "Zeta profile"),
        (&alpha, "alpha profile"),
        (&beta, "Beta profile"),
    ] {
        create_model_for_provider(&repository, provider, name, "model").unwrap();
    }
    for name in ["Zeta Persona", "alpha Persona", "Beta Persona"] {
        repository.create_persona(name, "Instructions").unwrap();
    }

    let models_snapshot = repository
        .management_snapshot(ManagementKind::Models)
        .unwrap();
    assert_eq!(
        models_snapshot
            .providers
            .iter()
            .map(|provider| provider.name.as_str())
            .collect::<Vec<_>>(),
        ["alpha", "Beta", "Zeta"]
    );
    let ManagementRows::Models(rows) = models_snapshot.rows else {
        panic!("wrong snapshot kind")
    };
    assert_eq!(
        rows.iter().map(|row| row.name.as_str()).collect::<Vec<_>>(),
        ["alpha profile", "Beta profile", "Zeta profile"]
    );

    let ManagementRows::Providers(rows) = repository
        .management_snapshot(ManagementKind::Providers)
        .unwrap()
        .rows
    else {
        panic!("wrong snapshot kind")
    };
    assert_eq!(
        rows.iter().map(|row| row.name.as_str()).collect::<Vec<_>>(),
        ["alpha", "Beta", "Zeta"]
    );

    let ManagementRows::Personas(rows) = repository
        .management_snapshot(ManagementKind::Personas)
        .unwrap()
        .rows
    else {
        panic!("wrong snapshot kind")
    };
    assert_eq!(
        rows.iter().map(|row| row.name.as_str()).collect::<Vec<_>>(),
        ["alpha Persona", "Beta Persona", "Zeta Persona"]
    );
}

#[test]
fn should_trace_provider_listing_timings_without_provider_or_vault_data() {
    use std::{io::Write, sync::Arc};

    struct Writer(Arc<Mutex<Vec<u8>>>);
    impl Write for Writer {
        fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().write(data)
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[derive(Default)]
    struct SlowVault(TestVault);
    impl CredentialVault for SlowVault {
        fn list(&self) -> Result<Vec<SavedKey>, String> {
            self.0.list()
        }
        fn get(&self, id: &str) -> Result<Option<String>, String> {
            std::thread::sleep(std::time::Duration::from_millis(30));
            self.0.get(id)
        }
        fn save(&self, id: &str, provider_name: &str, key: &str) -> Result<(), String> {
            self.0.save(id, provider_name, key)
        }
        fn rename(&self, id: &str, provider_name: &str) -> Result<(), String> {
            self.0.rename(id, provider_name)
        }
        fn forget(&self, id: &str) -> Result<(), String> {
            self.0.forget(id)
        }
    }

    struct FailingVault;
    impl CredentialVault for FailingVault {
        fn list(&self) -> Result<Vec<SavedKey>, String> {
            Err("private vault failure".to_owned())
        }
        fn get(&self, _: &str) -> Result<Option<String>, String> {
            Err("private vault failure".to_owned())
        }
        fn save(&self, _: &str, _: &str, _: &str) -> Result<(), String> {
            unreachable!()
        }
        fn rename(&self, _: &str, _: &str) -> Result<(), String> {
            Err("private vault failure".to_owned())
        }
        fn forget(&self, _: &str) -> Result<(), String> {
            unreachable!()
        }
    }

    let mut repository = test_repository();
    repository.vault = Box::<SlowVault>::default();
    let id = repository
        .create_provider(
            "private provider name",
            AdapterKind::OpenAI,
            "https://private.example.com/",
        )
        .unwrap();
    repository
        .vault
        .save(&id, "Old provider", "private credential")
        .unwrap();
    repository
        .create_provider(
            "another provider",
            AdapterKind::OpenAI,
            "https://example.com/",
        )
        .unwrap();

    let output = Arc::new(Mutex::new(Vec::new()));
    let writer = output.clone();
    let subscriber = tracing_subscriber::fmt()
        .without_time()
        .with_ansi(false)
        .with_max_level(tracing::Level::DEBUG)
        .with_writer(move || Writer(writer.clone()))
        .finish();
    tracing::subscriber::with_default(subscriber, || {
        let providers = repository.list_providers().unwrap();
        assert_eq!(
            providers
                .iter()
                .map(|provider| provider.name.as_str())
                .collect::<Vec<_>>(),
            ["another provider", "private provider name"]
        );
        assert!(!providers[0].api_key_saved);
        assert!(providers[1].api_key_saved);
        repository.vault = Box::new(FailingVault);
        assert_eq!(
            repository.list_providers().unwrap_err(),
            "private vault failure"
        );
    });

    let trace = String::from_utf8(output.lock().unwrap().clone()).unwrap();
    assert_eq!(trace.matches("configuration read lock").count(), 2);
    assert_eq!(trace.matches("credential vault lookup").count(), 3);
    assert_eq!(trace.matches("provider listing complete").count(), 2);
    assert!(trace.contains("ordinal=1"));
    assert!(trace.contains("ordinal=2"));
    assert!(trace.contains("success=false"));
    assert!(trace.contains("elapsed_ms="));
    let successful_lookups: Vec<_> = trace
        .lines()
        .filter(|line| line.contains("credential vault lookup") && line.contains("success=true"))
        .collect();
    assert_eq!(successful_lookups.len(), 2);
    for line in successful_lookups {
        let elapsed_ms: f64 = line
            .split_whitespace()
            .find_map(|field| field.strip_prefix("elapsed_ms="))
            .unwrap()
            .parse()
            .unwrap();
        assert!(elapsed_ms >= 30.0, "lookup time was {elapsed_ms} ms");
    }
    for private in [
        id.as_str(),
        "private provider name",
        "private.example.com",
        "private credential",
        "private vault failure",
    ] {
        assert!(!trace.contains(private), "trace exposed {private}");
    }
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
    let repository = test_repository();
    let first = create(&repository, "Primary");
    let second = create(&repository, "Secondary");
    repository.set_active(Some(&first.id)).unwrap();

    assert_eq!(repository.active().unwrap().unwrap().id, first.id);
    repository.set_active(Some(&second.id)).unwrap();
    update_provider(
        &repository,
        &provider_id(&repository, &second),
        "Secondary",
        AdapterKind::Anthropic,
        "https://api.anthropic.com/",
        true,
        None,
    )
    .unwrap();
    let renamed = repository
        .update_model_settings(
            &second.id,
            ModelSettingsInput {
                name: "Renamed",
                model_id: "claude-model",
                token_budget: second.token_budget(),
                reasoning_mode: second.reasoning_mode,
                pricing: ModelPricing::default(),
            },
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
        PERSONA_TEXT,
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
        .update_model_settings(
            &configuration.id,
            ModelSettingsInput {
                name: "Updated",
                model_id: "gpt-test",
                token_budget: configuration.token_budget(),
                reasoning_mode: configuration.reasoning_mode,
                pricing: ModelPricing::default(),
            },
        )
        .unwrap();
    let contents = fs::read_to_string(&path).unwrap();

    assert!(contents.contains(&configuration.id));
    assert!(contents.contains("Updated"));
    assert!(contents.contains("persona_text"));
    assert!(!contents.contains("system_text"));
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
fn should_load_existing_model_profiles_without_pricing_fields() {
    let path = std::env::temp_dir().join(format!(
        "dfcompanion-config-no-pricing-{}.json",
        new_configuration_id().unwrap()
    ));
    let stored = serde_json::json!({
        "providers": [{
            "id": "provider",
            "name": "Primary",
            "interaction_method": "OpenAI",
            "url": "https://api.openai.com/v1/"
        }],
        "configurations": [{
            "id": "profile",
            "name": "Existing profile",
            "provider_id": "provider",
            "model_id": "test-model",
            "context_window_tokens": DEFAULT_CONTEXT_WINDOW_TOKENS,
            "max_output_tokens": DEFAULT_MAX_OUTPUT_TOKENS,
            "reasoning_mode": "default"
        }],
        "active_id": "profile"
    });
    fs::write(&path, serde_json::to_vec(&stored).unwrap()).unwrap();

    let repository = ConfigurationRepository::load(path.clone()).unwrap();
    let active = repository.active().unwrap().unwrap();

    assert_eq!(active.pricing, ModelPricing::default());
    fs::remove_file(path).unwrap();
}

#[test]
fn should_persist_optional_model_pricing_and_reload_it() {
    let path = std::env::temp_dir().join(format!(
        "dfcompanion-config-pricing-{}.json",
        new_configuration_id().unwrap()
    ));
    let repository = ConfigurationRepository::load(path.clone()).unwrap();
    let profile = create(&repository, "Priced");
    let pricing = ModelPricing {
        input_per_million: Some(3.0),
        cached_input_per_million: Some(0.3),
        output_per_million: Some(15.0),
    };
    repository
        .update_model_settings(
            &profile.id,
            ModelSettingsInput {
                name: "Priced",
                model_id: "test-model",
                token_budget: profile.token_budget(),
                reasoning_mode: profile.reasoning_mode,
                pricing,
            },
        )
        .unwrap();

    let persisted: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    let reloaded = ConfigurationRepository::load(path.clone()).unwrap();
    let active = reloaded.try_get(&profile.id).unwrap().unwrap();

    assert_eq!(active.pricing, pricing);
    assert_eq!(
        persisted["configurations"][0]["pricing"]["input_per_million"],
        3.0
    );
    assert_eq!(
        persisted["configurations"][0]["pricing"]["cached_input_per_million"],
        0.3
    );
    assert_eq!(
        persisted["configurations"][0]["pricing"]["output_per_million"],
        15.0
    );
    fs::remove_file(path).unwrap();
}

#[test]
fn should_reject_negative_model_pricing() {
    let repository = test_repository();
    let profile = create(&repository, "Priced");
    let result = repository.update_model_settings(
        &profile.id,
        ModelSettingsInput {
            name: "Priced",
            model_id: "test-model",
            token_budget: profile.token_budget(),
            reasoning_mode: profile.reasoning_mode,
            pricing: ModelPricing {
                input_per_million: Some(-0.1),
                cached_input_per_million: None,
                output_per_million: None,
            },
        },
    );

    assert!(result.unwrap_err().contains("nonnegative"));
    assert_eq!(
        repository.try_get(&profile.id).unwrap().unwrap().pricing,
        ModelPricing::default()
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

    assert_eq!(
        file.provider_id_for_profile("existing").unwrap(),
        "existing"
    );
    assert_eq!(file.active_id.as_deref(), Some("existing"));
    let resolved = file.resolved(&file.configurations[0]).unwrap();
    assert_eq!(resolved.interaction_method, AdapterKind::Anthropic);
    assert_eq!(resolved.model_id, "deepseek-flash");
    assert_eq!(resolved.url, "https://api.deepseek.com/anthropic");
}

#[test]
fn should_persist_split_providers_when_an_existing_profile_is_saved() {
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
    let persisted: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    let reloaded = ConfigurationRepository::load(path.clone()).unwrap();
    let active = reloaded.active().unwrap().unwrap();

    assert_eq!(persisted["providers"][0]["id"], "existing");
    assert_eq!(persisted["configurations"][0]["provider_id"], "existing");
    assert!(persisted["configurations"][0].get("url").is_none());
    assert_eq!(active.interaction_method, AdapterKind::Anthropic);
    assert_eq!(active.model_id, "deepseek-flash");
    assert_eq!(active.url, "https://api.deepseek.com/anthropic");
    fs::remove_file(path).unwrap();
}

#[test]
fn should_reject_a_model_profile_with_a_missing_provider() {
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
    file.providers.clear();

    assert!(validate_file(&file)
        .unwrap_err()
        .contains("missing provider"));
}

#[test]
fn should_accept_shared_providers_when_loading_profiles() {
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

    assert!(validate_file(&file).is_ok());
}

#[test]
fn should_keep_shared_key_when_deleting_one_model_profile() {
    let repository = test_repository();
    let first = create(&repository, "First");
    repository.save_api_key(&first.id, "test-key").unwrap();
    let second = repository
        .create_with_shared_provider(&first.id, "Second", "second-model")
        .unwrap();

    repository.delete(&first.id).unwrap();
    assert_eq!(
        repository.get_api_key_for_configuration(&second).unwrap(),
        "test-key"
    );
}

#[test]
fn should_reload_model_profiles_that_share_an_provider() {
    let path = std::env::temp_dir().join(format!(
        "dfcompanion-shared-config-{}.json",
        new_configuration_id().unwrap()
    ));
    let repository = ConfigurationRepository::load(path.clone()).unwrap();
    let first = create(&repository, "First");
    let second = repository
        .create_with_shared_provider(&first.id, "Second", "second-model")
        .unwrap();

    let reloaded = ConfigurationRepository::load(path.clone()).unwrap();
    let file = reloaded.read().unwrap();
    assert_eq!(
        file.provider_id_for_profile(&first.id).unwrap(),
        file.provider_id_for_profile(&second.id).unwrap()
    );
    drop(file);
    fs::remove_file(path).unwrap();
}

#[test]
fn should_keep_provider_and_key_when_deleting_last_model_profile() {
    let repository = test_repository();
    let first = create(&repository, "First");
    repository.save_api_key(&first.id, "test-key").unwrap();
    let provider_id = repository
        .read()
        .unwrap()
        .provider_id_for_profile(&first.id)
        .unwrap()
        .to_owned();

    repository.delete(&first.id).unwrap();
    assert_eq!(
        repository.vault.get(&provider_id).unwrap().as_deref(),
        Some("test-key")
    );
    assert_eq!(repository.read().unwrap().providers.len(), 1);
}

#[test]
fn should_keep_key_when_provider_deletion_fails_to_persist() {
    let mut repository = test_repository();
    let profile = create(&repository, "First");
    repository.save_api_key(&profile.id, "test-key").unwrap();
    let provider_id = repository
        .read()
        .unwrap()
        .provider_id_for_profile(&profile.id)
        .unwrap()
        .to_owned();
    repository.delete(&profile.id).unwrap();
    let blocker = std::env::temp_dir().join(format!(
        "dfcompanion-config-blocker-{}-{}",
        std::process::id(),
        profile.id
    ));
    fs::write(&blocker, b"not a directory").unwrap();
    repository.path = Some(blocker.join("settings.json"));

    assert!(repository.delete_provider(&provider_id).is_err());
    assert_eq!(
        repository.vault.get(&provider_id).unwrap().as_deref(),
        Some("test-key")
    );
    fs::remove_file(blocker).unwrap();
}

#[test]
fn should_require_confirmation_when_changing_a_shared_connection() {
    let repository = test_repository();
    let first = create(&repository, "First");
    let second = repository
        .create_with_shared_provider(&first.id, "Second", "second-model")
        .unwrap();
    let id = provider_id(&repository, &first);

    assert!(update_provider(
        &repository,
        &id,
        "First",
        AdapterKind::Anthropic,
        "https://example.com/",
        false,
        None
    )
    .is_err());
    update_provider(
        &repository,
        &id,
        "First",
        AdapterKind::Anthropic,
        "https://example.com/",
        true,
        None,
    )
    .unwrap();
    assert_eq!(
        repository.try_get(&second.id).unwrap().unwrap().url,
        "https://example.com/"
    );
}

#[test]
fn should_require_confirmation_when_changing_a_connection_with_a_saved_key() {
    let repository = test_repository();
    let profile = create(&repository, "First");
    repository.save_api_key(&profile.id, "test-key").unwrap();

    let error = update_provider(
        &repository,
        &provider_id(&repository, &profile),
        "First",
        profile.interaction_method,
        "https://other.example/",
        false,
        None,
    )
    .unwrap_err();
    assert!(error.contains("Confirm"));
}

#[test]
fn should_create_a_profile_for_an_independent_provider_with_its_existing_key() {
    let repository = test_repository();
    repository
        .create_provider(
            "Provider",
            AdapterKind::OpenAI,
            "https://api.example.com/v1/",
        )
        .unwrap();
    let provider = repository.list_providers().unwrap().pop().unwrap();
    repository
        .save_provider_api_key(&provider.id, "test-key")
        .unwrap();

    let profile = create_model_for_provider(&repository, &provider.id, "Profile", "model").unwrap();
    assert_eq!(
        repository.get_api_key_for_configuration(&profile).unwrap(),
        "test-key"
    );
}

#[test]
fn should_persist_an_independent_provider_without_a_profile() {
    let path = std::env::temp_dir().join(format!(
        "dfcompanion-provider-config-{}.json",
        new_configuration_id().unwrap()
    ));
    let repository = ConfigurationRepository::load(path.clone()).unwrap();
    let id = repository
        .create_provider("Provider", AdapterKind::OpenAI, "https://example.com/v1/")
        .unwrap();

    let reloaded = ConfigurationRepository::load(path.clone()).unwrap();
    assert_eq!(reloaded.read().unwrap().providers[0].id, id);
    fs::remove_file(path).unwrap();
}

#[test]
fn should_reject_duplicate_provider_names_when_creating_an_provider() {
    let repository = test_repository();
    repository
        .create_provider("Provider", AdapterKind::OpenAI, "https://example.com/")
        .unwrap();

    assert!(repository
        .create_provider("provider", AdapterKind::OpenAI, "https://example.com/")
        .unwrap_err()
        .contains("already exists"));
}

#[test]
fn should_require_confirmation_when_changing_an_provider_connection() {
    let repository = test_repository();
    let id = repository
        .create_provider("Provider", AdapterKind::OpenAI, "https://example.com/")
        .unwrap();

    assert!(update_provider(
        &repository,
        &id,
        "Provider",
        AdapterKind::OpenAI,
        "https://other.example/",
        false,
        None
    )
    .unwrap_err()
    .contains("Confirm"));
}

#[test]
fn should_reject_stale_provider_edits_after_connection_changes() {
    let repository = test_repository();
    let id = repository
        .create_provider("Provider", AdapterKind::OpenAI, "https://example.com/")
        .unwrap();
    update_provider(
        &repository,
        &id,
        "Provider",
        AdapterKind::OpenAI,
        "https://other.example/",
        true,
        None,
    )
    .unwrap();

    assert!(update_provider(
        &repository,
        &id,
        "Provider",
        AdapterKind::OpenAI,
        "https://example.com/",
        true,
        Some((AdapterKind::OpenAI, "https://example.com/")),
    )
    .unwrap_err()
    .contains("changed while this form was open"));
}

#[test]
fn should_clear_custom_discovery_for_an_provider_without_profiles() {
    let repository = test_repository();
    let profile = create(&repository, "First");
    let provider_id = repository
        .read()
        .unwrap()
        .provider_id_for_profile(&profile.id)
        .unwrap()
        .to_owned();
    repository
        .set_discovery_override(
            &profile.id,
            "https://api.openai.com/v1/catalog",
            Some(AdapterKind::OpenAI),
            false,
            false,
        )
        .unwrap();
    repository.delete(&profile.id).unwrap();

    set_provider_discovery_override(&repository, &provider_id, "", None, false, false, None)
        .unwrap();
    update_provider(
        &repository,
        &provider_id,
        "Provider",
        AdapterKind::OpenAI,
        "https://other.example/",
        true,
        None,
    )
    .unwrap();
}

#[test]
fn should_reject_stale_provider_discovery_edits_after_connection_changes() {
    let repository = test_repository();
    let id = repository
        .create_provider("Provider", AdapterKind::OpenAI, "https://example.com/")
        .unwrap();
    update_provider(
        &repository,
        &id,
        "Provider",
        AdapterKind::OpenAI,
        "https://other.example/",
        true,
        None,
    )
    .unwrap();

    let error = set_provider_discovery_override(
        &repository,
        &id,
        "https://catalog.example/models",
        Some(AdapterKind::OpenAI),
        true,
        false,
        Some((AdapterKind::OpenAI, "https://example.com/")),
    )
    .unwrap_err();
    assert!(error.contains("changed while this form was open"));
}

#[test]
fn should_reject_deletion_when_an_provider_has_model_profiles() {
    let repository = test_repository();
    let profile = create(&repository, "First");
    let provider_id = repository
        .read()
        .unwrap()
        .provider_id_for_profile(&profile.id)
        .unwrap()
        .to_owned();

    assert!(repository
        .delete_provider(&provider_id)
        .unwrap_err()
        .contains("model profiles"));
}

#[test]
fn should_list_and_explicitly_delete_an_orphaned_key_after_deleting_its_provider() {
    let repository = test_repository();
    repository
        .create_provider(
            "Provider",
            AdapterKind::OpenAI,
            "https://api.example.com/v1/",
        )
        .unwrap();
    let provider = repository.list_providers().unwrap().pop().unwrap();
    repository
        .save_provider_api_key(&provider.id, "test-key")
        .unwrap();

    repository.delete_provider(&provider.id).unwrap();
    let credentials = repository.list_credentials().unwrap();
    assert_eq!(credentials.len(), 1);
    assert_eq!(credentials[0].id, provider.id);
    assert!(credentials[0].provider_name.is_none());
    assert!(credentials[0].saved);
    repository.forget_provider_api_key(&provider.id).unwrap();
    assert!(repository.list_credentials().unwrap().is_empty());
}

#[test]
fn should_list_providers_alphabetically_followed_by_orphaned_keys_by_name() {
    let repository = test_repository();
    let zeta = repository
        .create_provider("Zeta", AdapterKind::OpenAI, "https://zeta.example/")
        .unwrap();
    let alpha = repository
        .create_provider("alpha", AdapterKind::OpenAI, "https://alpha.example/")
        .unwrap();
    let beta = repository
        .create_provider("Beta", AdapterKind::OpenAI, "https://beta.example/")
        .unwrap();
    repository.save_provider_api_key(&zeta, "zeta-key").unwrap();
    repository.vault.save("orphan-b", "Earlier", "b").unwrap();
    repository
        .vault
        .save("orphan-a", "Old provider", "a")
        .unwrap();

    let credentials = repository.list_credentials().unwrap();
    let provider_names: Vec<_> = credentials
        .iter()
        .filter_map(|credential| credential.provider_name.as_deref())
        .collect();
    assert_eq!(provider_names, ["alpha", "Beta", "Zeta"]);
    let unassigned: Vec<_> = credentials
        .iter()
        .filter(|credential| credential.provider_name.is_none())
        .map(|credential| credential.id.as_str())
        .collect();
    assert_eq!(unassigned, ["orphan-b", "orphan-a"]);
    assert!(
        credentials
            .iter()
            .find(|credential| credential.id == zeta)
            .unwrap()
            .saved
    );
    assert!(
        !credentials
            .iter()
            .find(|credential| credential.id == alpha)
            .unwrap()
            .saved
    );
    assert!(
        !credentials
            .iter()
            .find(|credential| credential.id == beta)
            .unwrap()
            .saved
    );
    assert!(credentials
        .iter()
        .find(|credential| credential.id == alpha)
        .unwrap()
        .vault_identifier
        .contains(&alpha[..8]));
}

#[test]
fn should_forget_only_unassigned_api_keys() {
    let repository = test_repository();
    let kept = repository
        .create_provider("Kept", AdapterKind::OpenAI, "https://kept.example/")
        .unwrap();
    repository.save_provider_api_key(&kept, "kept-key").unwrap();
    let orphan = repository
        .create_provider("Orphan", AdapterKind::OpenAI, "https://orphan.example/")
        .unwrap();
    repository
        .save_provider_api_key(&orphan, "orphan-key")
        .unwrap();
    repository.delete_provider(&orphan).unwrap();
    repository
        .vault
        .save("stray", "Old provider", "stray-key")
        .unwrap();

    let removed = repository
        .forget_unassigned_api_keys(&[
            kept.clone(),
            orphan.clone(),
            orphan.clone(),
            "missing".to_owned(),
            "stray".to_owned(),
        ])
        .unwrap();

    assert_eq!(removed, 2);
    assert_eq!(
        repository.vault.get(&kept).unwrap().as_deref(),
        Some("kept-key")
    );
    assert_eq!(repository.vault.get(&orphan).unwrap(), None);
    assert_eq!(repository.vault.get("stray").unwrap(), None);
}

fn management_draft(repository: &ConfigurationRepository, kind: ManagementKind) -> ManagementDraft {
    let snapshot = repository.management_snapshot(kind).unwrap();
    ManagementDraft {
        baseline: snapshot.baseline,
        rows: snapshot.rows,
    }
}

#[test]
fn should_create_multiple_new_rows_in_each_management_list() {
    for kind in [
        ManagementKind::Personas,
        ManagementKind::Providers,
        ManagementKind::Models,
    ] {
        let repository = test_repository();
        let provider = repository
            .create_provider(
                "Saved provider",
                AdapterKind::OpenAI,
                "https://example.com/",
            )
            .unwrap();
        create_model_for_provider(&repository, &provider, "Saved profile", "model").unwrap();
        repository
            .create_persona("Saved Persona", "Instructions")
            .unwrap();
        let mut draft = management_draft(&repository, kind);
        let mut json = serde_json::to_value(&draft.rows).unwrap();
        let rows = json["rows"].as_array_mut().unwrap();
        for name in ["new 1", "new 2"] {
            let mut row = rows[0].clone();
            row["id"] = "".into();
            row["name"] = name.into();
            rows.push(row);
        }
        draft.rows = serde_json::from_value(json).unwrap();
        repository.apply_management(kind, draft).unwrap();
        let saved =
            serde_json::to_value(repository.management_snapshot(kind).unwrap().rows).unwrap();
        let names = saved["rows"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r["name"].as_str().unwrap())
            .collect::<Vec<_>>();
        assert_eq!(names.len(), 3);
        assert!(names.contains(&"new 1"), "{names:?}");
        assert!(names.contains(&"new 2"), "{names:?}");
        assert_eq!(&names[..2], ["new 1", "new 2"], "{names:?}");
    }
}

#[test]
fn should_name_the_first_duplicate_in_each_management_list() {
    let repository = test_repository();
    for name in ["First", "Second", "Third", "Fourth"] {
        repository.create_persona(name, "Instructions").unwrap();
        let provider = repository
            .create_provider(name, AdapterKind::OpenAI, "https://example.com/")
            .unwrap();
        create_model_for_provider(&repository, &provider, name, "model").unwrap();
    }
    for kind in [
        ManagementKind::Personas,
        ManagementKind::Providers,
        ManagementKind::Models,
    ] {
        let mut draft = management_draft(&repository, kind);
        let original = draft.baseline.clone();
        let mut json = serde_json::to_value(&draft.rows).unwrap();
        for (index, name) in ["Duplicated name", " DUPLICATED NAME ", "Later", "later"]
            .iter()
            .enumerate()
        {
            json["rows"][index]["name"] = (*name).into();
        }
        draft.rows = serde_json::from_value(json).unwrap();
        let error = repository.apply_management(kind, draft).unwrap_err();
        assert!(error.contains("\"DUPLICATED NAME\""), "{error}");
        assert!(!error.contains("Later"), "{error}");
        assert_eq!(
            repository.management_snapshot(kind).unwrap().baseline,
            original
        );
    }
}

#[test]
fn should_persist_all_persona_drafts_together_including_name_swaps() {
    let path = std::env::temp_dir().join(format!(
        "dfcompanion-drafts-{}.json",
        new_configuration_id().unwrap()
    ));
    let repository = ConfigurationRepository::load(path.clone()).unwrap();
    let first_id = repository
        .create_persona("First", "First instructions")
        .unwrap();
    let second_id = repository
        .create_persona("Second", "Second instructions")
        .unwrap();
    let mut draft = management_draft(&repository, ManagementKind::Personas);
    let ManagementRows::Personas(rows) = &mut draft.rows else {
        panic!("wrong draft kind")
    };
    rows[0].name = "Second".to_owned();
    rows[1].name = "First".to_owned();
    rows[1].persona_text = "Changed second instructions".to_owned();
    repository
        .apply_management(ManagementKind::Personas, draft)
        .unwrap();
    let reloaded = ConfigurationRepository::load(path.clone()).unwrap();
    let saved = reloaded.list_personas().unwrap().0;
    assert_eq!(
        saved.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(),
        ["None", "First", "Second"]
    );
    let first = saved.iter().find(|p| p.id == first_id).unwrap();
    let second = saved.iter().find(|p| p.id == second_id).unwrap();
    assert_eq!(first.name, "Second");
    assert_eq!(second.name, "First");
    assert_eq!(second.persona_text, "Changed second instructions");
    fs::remove_file(path).unwrap();
}

#[test]
fn should_leave_every_row_unchanged_when_one_persona_draft_is_invalid() {
    let repository = test_repository();
    repository.create_persona("First", "Original").unwrap();
    repository.create_persona("Second", "Original").unwrap();
    let mut draft = management_draft(&repository, ManagementKind::Personas);
    let original = draft.baseline.clone();
    let ManagementRows::Personas(rows) = &mut draft.rows else {
        panic!("wrong draft kind")
    };
    rows[0].name = "Edited".to_owned();
    rows[1].persona_text.clear();
    assert!(repository
        .apply_management(ManagementKind::Personas, draft)
        .is_err());
    assert_eq!(
        repository
            .management_snapshot(ManagementKind::Personas)
            .unwrap()
            .baseline,
        original
    );
}

#[test]
fn should_reject_a_stale_management_snapshot_without_overwriting_newer_settings() {
    let repository = test_repository();
    let id = repository.create_persona("First", "Original").unwrap();
    let draft = management_draft(&repository, ManagementKind::Personas);
    repository
        .update_persona(&id, "First", "Newer saved instructions")
        .unwrap();
    assert!(repository
        .apply_management(ManagementKind::Personas, draft)
        .unwrap_err()
        .contains("changed elsewhere"));
    assert_eq!(
        repository.list_personas().unwrap().0[1].persona_text,
        "Newer saved instructions"
    );
}

#[test]
fn should_leave_saved_rows_unchanged_when_a_management_save_cannot_persist() {
    let mut repository = test_repository();
    repository.create_persona("First", "Original").unwrap();
    let mut draft = management_draft(&repository, ManagementKind::Personas);
    let original = draft.baseline.clone();
    let ManagementRows::Personas(rows) = &mut draft.rows else {
        panic!("wrong draft kind")
    };
    rows[0].name = "Edited".to_owned();
    let blocker = std::env::temp_dir().join(format!(
        "dfcompanion-draft-blocker-{}",
        new_configuration_id().unwrap()
    ));
    fs::write(&blocker, b"not a directory").unwrap();
    repository.path = Some(blocker.join("settings.json"));
    assert!(repository
        .apply_management(ManagementKind::Personas, draft)
        .is_err());
    assert_eq!(
        repository
            .management_snapshot(ManagementKind::Personas)
            .unwrap()
            .baseline,
        original
    );
    fs::remove_file(blocker).unwrap();
}

#[test]
fn should_retain_credentials_when_a_management_batch_deletes_an_provider() {
    let repository = test_repository();
    let id = repository
        .create_provider("Provider", AdapterKind::OpenAI, "https://example.com/")
        .unwrap();
    repository
        .save_provider_api_key(&id, "sentinel-secret")
        .unwrap();
    let mut draft = management_draft(&repository, ManagementKind::Providers);
    let ManagementRows::Providers(rows) = &mut draft.rows else {
        panic!("wrong draft kind")
    };
    rows[0].deleted = true;
    repository
        .apply_management(ManagementKind::Providers, draft)
        .unwrap();
    let orphan = repository.list_credentials().unwrap().pop().unwrap();
    assert_eq!(orphan.id, id);
    assert!(orphan.provider_name.is_none());
    assert!(orphan.saved);
}

#[test]
fn should_keep_the_provider_name_with_its_saved_key() {
    let repository = test_repository();
    let id = repository
        .create_provider("Before", AdapterKind::OpenAI, "https://example.com/")
        .unwrap();
    repository.save_provider_api_key(&id, "test-key").unwrap();
    for (name, deleted) in [("After", false), ("After", true)] {
        let mut draft = management_draft(&repository, ManagementKind::Providers);
        let ManagementRows::Providers(rows) = &mut draft.rows else {
            panic!("wrong draft kind")
        };
        rows[0].name = name.to_owned();
        rows[0].deleted = deleted;
        repository
            .apply_management(ManagementKind::Providers, draft)
            .unwrap();
    }
    let orphan = repository.list_credentials().unwrap().pop().unwrap();
    assert_eq!(orphan.deleted_provider_name.as_deref(), Some("After"));
    assert_eq!(
        repository.vault.get(&id).unwrap().as_deref(),
        Some("test-key")
    );
}

#[test]
fn should_reject_batch_provider_deletion_when_a_profile_still_uses_it() {
    let repository = test_repository();
    let profile = create(&repository, "First");
    let mut draft = management_draft(&repository, ManagementKind::Providers);
    let original = draft.baseline.clone();
    let ManagementRows::Providers(rows) = &mut draft.rows else {
        panic!("wrong draft kind")
    };
    rows[0].deleted = true;
    assert!(repository
        .apply_management(ManagementKind::Providers, draft)
        .unwrap_err()
        .contains("Remove all model profiles"));
    assert!(repository.try_get(&profile.id).unwrap().is_some());
    assert_eq!(
        repository
            .management_snapshot(ManagementKind::Providers)
            .unwrap()
            .baseline,
        original
    );
}

#[test]
fn should_require_connection_confirmation_for_a_management_batch() {
    let repository = test_repository();
    repository
        .create_provider("Provider", AdapterKind::OpenAI, "https://example.com/")
        .unwrap();
    let mut draft = management_draft(&repository, ManagementKind::Providers);
    let original = draft.baseline.clone();
    let ManagementRows::Providers(rows) = &mut draft.rows else {
        panic!("wrong draft kind")
    };
    rows[0].url = "https://other.example/".to_owned();
    assert!(repository
        .apply_management(ManagementKind::Providers, draft)
        .unwrap_err()
        .contains("Confirm"));
    assert_eq!(
        repository
            .management_snapshot(ManagementKind::Providers)
            .unwrap()
            .baseline,
        original
    );
}

#[test]
fn should_save_provider_notes_without_connection_confirmation_and_reload_them() {
    let path = std::env::temp_dir().join(format!(
        "dfcompanion-provider-notes-{}.json",
        new_configuration_id().unwrap()
    ));
    let repository = ConfigurationRepository::load(path.clone()).unwrap();
    let id = repository
        .create_provider("Provider", AdapterKind::OpenAI, "https://example.com/")
        .unwrap();
    let mut draft = management_draft(&repository, ManagementKind::Providers);
    let ManagementRows::Providers(rows) = &mut draft.rows else {
        panic!("wrong draft kind")
    };
    rows[0].notes = "  First line.\nSecond line.  ".to_owned();
    let mut new_row = rows[0].clone();
    new_row.id.clear();
    new_row.name = "Second".to_owned();
    new_row.notes = "Second provider notes.".to_owned();
    rows.push(new_row);
    repository
        .apply_management(ManagementKind::Providers, draft)
        .unwrap();

    let reloaded = ConfigurationRepository::load(path.clone()).unwrap();
    let providers = reloaded.list_providers().unwrap();
    let saved = providers.iter().find(|p| p.id == id).unwrap();
    assert_eq!(saved.notes, "First line.\nSecond line.");
    let second = providers.iter().find(|p| p.name == "Second").unwrap();
    assert_eq!(second.notes, "Second provider notes.");
    let snapshot = reloaded
        .management_snapshot(ManagementKind::Providers)
        .unwrap();
    let ManagementRows::Providers(rows) = snapshot.rows else {
        panic!("wrong snapshot kind")
    };
    assert_eq!(
        rows.iter().find(|row| row.id == id).unwrap().notes.as_str(),
        "First line.\nSecond line."
    );
    fs::remove_file(path).unwrap();
}

#[test]
fn should_reject_provider_notes_over_the_size_limit() {
    let repository = test_repository();
    let id = repository
        .create_provider("Provider", AdapterKind::OpenAI, "https://example.com/")
        .unwrap();
    let mut draft = management_draft(&repository, ManagementKind::Providers);
    let ManagementRows::Providers(rows) = &mut draft.rows else {
        panic!("wrong draft kind")
    };
    rows[0].notes = "x".repeat(MAX_PROVIDER_NOTES_BYTES + 1);
    let error = repository
        .apply_management(ManagementKind::Providers, draft)
        .unwrap_err();
    assert!(error.contains("Provider notes"), "{error}");
    assert!(repository
        .list_providers()
        .unwrap()
        .iter()
        .find(|provider| provider.id == id)
        .unwrap()
        .notes
        .is_empty());
}

#[test]
fn should_save_model_changes_and_a_duplicate_in_one_management_batch() {
    let repository = test_repository();
    let profile = create(&repository, "First");
    let mut draft = management_draft(&repository, ManagementKind::Models);
    let ManagementRows::Models(rows) = &mut draft.rows else {
        panic!("wrong draft kind")
    };
    rows[0].model_id = "edited-model".to_owned();
    rows[0].input_per_million = Some(3.0);
    rows[0].cached_input_per_million = Some(0.3);
    rows[0].output_per_million = Some(15.0);
    let mut duplicate = rows[0].clone();
    duplicate.id.clear();
    duplicate.name = "Duplicate".to_owned();
    rows.push(duplicate);
    repository
        .apply_management(ManagementKind::Models, draft)
        .unwrap();
    let (models, active) = repository.list().unwrap();
    let expected_pricing = ModelPricing {
        input_per_million: Some(3.0),
        cached_input_per_million: Some(0.3),
        output_per_million: Some(15.0),
    };
    assert_eq!(active.as_deref(), Some(profile.id.as_str()));
    assert_eq!(models.len(), 2);
    assert!(models.iter().all(|m| m.model_id == "edited-model"));
    assert!(models.iter().all(|m| m.pricing == expected_pricing));
    let snapshot = repository
        .management_snapshot(ManagementKind::Models)
        .unwrap();
    let ManagementRows::Models(rows) = snapshot.rows else {
        panic!("wrong snapshot kind")
    };
    assert!(rows.iter().all(|row| row.input_per_million == Some(3.0)
        && row.cached_input_per_million == Some(0.3)
        && row.output_per_million == Some(15.0)));
}

#[test]
fn should_preserve_changed_provider_connection_when_saving_an_open_profile() {
    let repository = test_repository();
    let profile = create(&repository, "First");
    let provider_id = repository
        .read()
        .unwrap()
        .provider_id_for_profile(&profile.id)
        .unwrap()
        .to_owned();
    update_provider(
        &repository,
        &provider_id,
        "Provider",
        AdapterKind::OpenAI,
        "https://other.example/",
        true,
        None,
    )
    .unwrap();

    let result = repository
        .update_model_settings(
            &profile.id,
            ModelSettingsInput {
                name: &profile.name,
                model_id: &profile.model_id,
                token_budget: profile.token_budget(),
                reasoning_mode: profile.reasoning_mode,
                pricing: ModelPricing::default(),
            },
        )
        .unwrap();
    assert_eq!(result.url, "https://other.example/");
}

#[test]
fn should_not_return_a_key_for_a_stale_or_unsaved_connection() {
    let repository = test_repository();
    let profile = create(&repository, "First");
    repository.save_api_key(&profile.id, "test-key").unwrap();

    assert!(repository
        .api_key_for_connection(
            &profile.id,
            profile.interaction_method,
            "https://example.com/"
        )
        .is_err());
}

#[test]
fn should_report_missing_key_for_shared_provider() {
    let repository = test_repository();
    let first = create(&repository, "First");
    let second = repository
        .create_with_shared_provider(&first.id, "Second", "second-model")
        .unwrap();

    assert!(repository.get_api_key_for_configuration(&second).is_err());
}

#[test]
fn should_use_shared_custom_discovery_without_changing_chat_connection() {
    let repository = test_repository();
    let first = create(&repository, "First");
    let second = repository
        .create_with_shared_provider(&first.id, "Second", "second-model")
        .unwrap();
    repository.save_api_key(&first.id, "test-key").unwrap();
    repository
        .set_discovery_override(
            &first.id,
            "https://api.openai.com/custom/catalog",
            Some(AdapterKind::Anthropic),
            false,
            true,
        )
        .unwrap();

    let target = repository
        .discovery_target_for_connection(&second.id, second.interaction_method, &second.url)
        .unwrap();
    assert_eq!(
        (target.url.as_str(), target.protocol, target.key.as_deref()),
        (
            "https://api.openai.com/custom/catalog",
            AdapterKind::Anthropic,
            Some("test-key")
        )
    );
    assert_eq!(
        repository.try_get(&second.id).unwrap().unwrap().url,
        second.url
    );
}

#[test]
fn should_use_provider_discovery_and_key_before_any_profile_exists() {
    let repository = test_repository();
    let id = repository
        .create_provider(
            "Provider",
            AdapterKind::Anthropic,
            "https://example.com/anthropic",
        )
        .unwrap();
    repository.save_provider_api_key(&id, "test-key").unwrap();
    set_provider_discovery_override(
        &repository,
        &id,
        "https://example.com/v1/models",
        Some(AdapterKind::OpenAI),
        false,
        false,
        None,
    )
    .unwrap();

    let target = repository.discovery_target_for_provider(&id).unwrap();
    assert_eq!(
        (target.protocol, target.url.as_str(), target.key.as_deref()),
        (
            AdapterKind::OpenAI,
            "https://example.com/v1/models",
            Some("test-key")
        )
    );
}

#[test]
fn should_require_explicit_approval_for_external_model_list_origin() {
    let repository = test_repository();
    let profile = create(&repository, "First");

    let error = repository
        .set_discovery_override(
            &profile.id,
            "https://other.example/models",
            Some(AdapterKind::OpenAI),
            false,
            false,
        )
        .unwrap_err();
    assert!(error.contains("different model-list origin"));
    assert!(repository
        .discovery_override_for_profile(&profile.id)
        .unwrap()
        .is_none());
}

#[test]
fn should_require_confirmation_when_changing_shared_discovery() {
    let repository = test_repository();
    let first = create(&repository, "First");
    repository
        .create_with_shared_provider(&first.id, "Second", "second-model")
        .unwrap();

    let error = repository
        .set_discovery_override(
            &first.id,
            "https://api.openai.com/v1/catalog",
            Some(AdapterKind::OpenAI),
            false,
            false,
        )
        .unwrap_err();
    assert!(error.contains("every profile"));
}

#[test]
fn should_reject_chat_origin_change_while_custom_discovery_is_saved() {
    let repository = test_repository();
    let profile = create(&repository, "First");
    repository
        .set_discovery_override(
            &profile.id,
            "https://api.openai.com/v1/catalog",
            Some(AdapterKind::OpenAI),
            false,
            false,
        )
        .unwrap();

    let error = update_provider(
        &repository,
        &provider_id(&repository, &profile),
        "First",
        profile.interaction_method,
        "https://other.example/",
        true,
        None,
    )
    .unwrap_err();
    assert!(error.contains("Remove the custom model-list endpoint"));
}

#[test]
fn should_reject_unapproved_external_discovery_when_loading_settings() {
    let repository = test_repository();
    create(&repository, "First");
    let mut file = repository.read().unwrap().clone();
    file.providers[0].discovery = Some(DiscoveryOverride {
        url: "https://other.example/models".to_owned(),
        protocol: AdapterKind::OpenAI,
        approved_chat_origin: None,
        approved_discovery_origin: None,
    });

    assert!(validate_file(&file)
        .unwrap_err()
        .contains("not been approved"));
}

#[test]
fn should_reject_changed_discovery_origin_when_loading_settings() {
    let repository = test_repository();
    let profile = create(&repository, "First");
    repository
        .set_discovery_override(
            &profile.id,
            "https://approved.example/models",
            Some(AdapterKind::OpenAI),
            true,
            false,
        )
        .unwrap();
    let mut file = repository.read().unwrap().clone();
    file.providers[0].discovery.as_mut().unwrap().url = "https://other.example/models".to_owned();

    assert!(validate_file(&file)
        .unwrap_err()
        .contains("not been approved"));
}

#[test]
fn should_reject_model_list_urls_with_query_strings() {
    let repository = test_repository();
    let profile = create(&repository, "First");

    assert!(repository
        .set_discovery_override(
            &profile.id,
            "https://api.openai.com/models?token=secret",
            Some(AdapterKind::OpenAI),
            false,
            false,
        )
        .is_err());
}

#[test]
fn should_reject_model_list_urls_that_exceed_limit_after_normalization() {
    let repository = test_repository();
    let profile = create(&repository, "First");
    let url = format!("https://api.openai.com/{}", "\u{e9}".repeat(150));

    assert!(repository
        .set_discovery_override(&profile.id, &url, Some(AdapterKind::OpenAI), false, false,)
        .is_err());
}

#[test]
fn should_preserve_exact_discovery_path_when_saving() {
    let repository = test_repository();
    let profile = create(&repository, "First");
    repository
        .set_discovery_override(
            &profile.id,
            "https://api.openai.com/v1/models",
            Some(AdapterKind::OpenAI),
            false,
            false,
        )
        .unwrap();

    assert_eq!(
        repository
            .discovery_override_for_profile(&profile.id)
            .unwrap()
            .unwrap()
            .url,
        "https://api.openai.com/v1/models"
    );
}

#[test]
fn should_reload_an_approved_external_model_list_endpoint() {
    let path = std::env::temp_dir().join(format!(
        "dfcompanion-discovery-config-{}.json",
        new_configuration_id().unwrap()
    ));
    let repository = ConfigurationRepository::load(path.clone()).unwrap();
    let profile = create(&repository, "First");
    repository
        .set_discovery_override(
            &profile.id,
            "https://other.example/catalog",
            Some(AdapterKind::OpenAI),
            true,
            false,
        )
        .unwrap();

    let reloaded = ConfigurationRepository::load(path.clone()).unwrap();
    assert_eq!(
        reloaded
            .discovery_override_for_profile(&profile.id)
            .unwrap()
            .unwrap()
            .url,
        "https://other.example/catalog"
    );
    fs::remove_file(path).unwrap();
}

#[test]
fn should_reject_token_budgets_when_output_consumes_too_much_context() {
    let repository = ConfigurationRepository::in_memory();
    let id = repository
        .create_provider(
            "Provider",
            AdapterKind::OpenAI,
            "https://api.openai.com/v1/",
        )
        .unwrap();
    let result = repository.create_model_for_provider_with_settings(
        &id,
        ModelSettingsInput {
            name: "Too small",
            model_id: "model",
            token_budget: TokenBudget {
                context_window_tokens: 11_999,
                max_output_tokens: 8_000,
            },
            reasoning_mode: ReasoningMode::Default,
            pricing: ModelPricing::default(),
        },
    );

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
fn should_resolve_fortress_personas_independently_of_the_global_persona() {
    let repository = test_repository();
    let profile = create(&repository, "Active");
    let fortress_persona_id = repository
        .create_persona("Fortress voice", "Speak as a careful chronicler.")
        .unwrap();
    repository
        .set_active_persona(Some("builtin-default"))
        .unwrap();

    let global = repository.active().unwrap().unwrap();
    let fortress = repository
        .active_for_persona(Some(&fortress_persona_id))
        .unwrap()
        .unwrap();

    assert!(global.persona_text.is_empty());
    assert_eq!(fortress.persona_text, "Speak as a careful chronicler.");
    assert_eq!(fortress.id, profile.id);
    let (personas, _) = repository.list_personas().unwrap();
    assert!(personas
        .iter()
        .find(|persona| persona.built_in)
        .unwrap()
        .persona_text
        .is_empty());
}

#[test]
fn should_report_the_active_persona_text_without_an_active_model() {
    let repository = test_repository();
    assert!(repository.active_persona_text(None).unwrap().is_empty());
    let id = repository
        .create_persona("Chronicler", "Write carefully.")
        .unwrap();
    repository.set_active_persona(Some(&id)).unwrap();

    assert_eq!(
        repository.active_persona_text(None).unwrap(),
        "Write carefully."
    );
    assert!(repository
        .active_persona_text(Some("builtin-default"))
        .unwrap()
        .is_empty());
    assert!(repository
        .active_persona_text(Some("deleted-persona"))
        .unwrap_err()
        .contains("no longer exists"));
}

#[test]
fn should_allow_a_fortress_to_select_the_default_over_a_custom_global_persona() {
    let repository = test_repository();
    let profile = create(&repository, "Active");
    let custom_persona_id = repository
        .create_persona("Global voice", "Speak as a chronicler.")
        .unwrap();
    repository
        .set_active_persona(Some(&custom_persona_id))
        .unwrap();

    let fortress = repository
        .active_for_persona(Some("builtin-default"))
        .unwrap()
        .unwrap();

    assert_eq!(fortress.id, profile.id);
    assert!(fortress.persona_text.is_empty());
}

#[test]
fn should_require_a_replacement_for_a_missing_fortress_persona() {
    let repository = test_repository();
    create(&repository, "Active");

    let error = repository
        .active_for_persona(Some("deleted-persona"))
        .unwrap_err();

    assert!(error.contains("no longer exists"));
    assert!(error.contains("Choose another"));
}

#[test]
fn should_reject_a_persona_without_instructions_when_created() {
    let repository = test_repository();

    let error = repository
        .create_persona("Empty instructions", " \n ")
        .unwrap_err();

    assert!(error.contains("Persona instructions"));
}

#[test]
fn should_reject_empty_instructions_when_updating_a_persona() {
    let repository = test_repository();
    let id = repository
        .create_persona("Chronicler", "Write carefully.")
        .unwrap();

    let error = repository
        .update_persona(&id, "Chronicler", "  ")
        .unwrap_err();

    assert!(error.contains("Persona instructions"));
    let (personas, _) = repository.list_personas().unwrap();
    assert_eq!(
        personas
            .iter()
            .find(|persona| persona.id == id)
            .unwrap()
            .persona_text,
        "Write carefully."
    );
}

#[test]
fn should_persist_personas_separately_from_model_profiles() {
    let path = std::env::temp_dir().join(format!(
        "dfcompanion-persona-config-test-{}.json",
        std::process::id()
    ));
    let repository = ConfigurationRepository::load(path.clone()).unwrap();
    let profile = create(&repository, "Active");
    let contents = fs::read_to_string(&path).unwrap();
    let saved: serde_json::Value = serde_json::from_str(&contents).unwrap();

    assert_eq!(saved["personas"][0]["persona_text"], PERSONA_TEXT);
    assert!(saved["personas"][0].get("system_text").is_none());
    assert!(saved["configurations"][0].get("system_text").is_none());
    assert_eq!(
        repository.active().unwrap().unwrap().persona_text,
        PERSONA_TEXT
    );
    assert!(repository.try_get(&profile.id).unwrap().is_some());

    fs::remove_file(path).unwrap();
}

#[test]
fn should_load_legacy_persona_text_from_the_system_text_key() {
    let persona: Persona = serde_json::from_value(serde_json::json!({
        "id": "legacy-persona",
        "name": "Legacy",
        "system_text": PERSONA_TEXT
    }))
    .unwrap();

    assert_eq!(persona.persona_text, PERSONA_TEXT);
    let saved = serde_json::to_value(persona).unwrap();
    assert_eq!(saved["persona_text"], PERSONA_TEXT);
    assert!(saved.get("system_text").is_none());
}

#[test]
fn should_keep_the_default_persona_selected_when_creating_a_persona() {
    let repository = test_repository();
    repository
        .set_active_persona(Some("builtin-default"))
        .unwrap();
    repository
        .create_persona("New persona", "A different voice.")
        .unwrap();

    assert!(repository.active_for_persona(None).unwrap().is_none());
    assert_eq!(
        repository.list_personas().unwrap().1.as_deref(),
        Some("builtin-default")
    );
}

#[test]
fn deleting_an_inactive_configuration_preserves_active_selection() {
    let repository = test_repository();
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
