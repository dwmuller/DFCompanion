use futures_util::StreamExt;
use genai::adapter::AdapterKind;
use genai::resolver::{AuthData, Endpoint, ProviderConfig};
use genai::Client;
use serde::{Deserialize, Serialize};

use crate::ai_config::DiscoveryTarget;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ProviderPreset {
    pub name: String,
    /// Suggested starting text for the provider's Notes field.
    #[serde(default)]
    pub notes: String,
    pub api_url: String,
    pub adapter_kind: AdapterKind,
    /// Blank when the provider uses the default discovery route for `adapter_kind`.
    pub discovery_url: String,
    /// Blank when `discovery_url` is blank; otherwise the model-list protocol to use.
    #[serde(default)]
    pub discovery_protocol: String,
    pub models: Vec<String>,
}

pub fn built_in_provider_presets() -> Result<Vec<ProviderPreset>, String> {
    let presets: Vec<ProviderPreset> =
        serde_json::from_str(include_str!("../data/ai-provider-presets.json"))
            .map_err(|error| format!("Could not load built-in AI provider presets: {error}"))?;
    let mut names = std::collections::HashSet::new();
    for preset in &presets {
        if preset.name.trim().is_empty()
            || !crate::ai_config::is_supported_interaction_method(preset.adapter_kind)
            || !names.insert(preset.name.to_lowercase())
        {
            return Err("Built-in AI provider preset data is invalid.".to_owned());
        }

        crate::ai_config::normalize_url(&preset.api_url).map_err(|error| {
            format!(
                "Invalid URL for built-in provider preset {}: {error}",
                preset.name
            )
        })?;
        crate::ai_config::validate_provider_notes(&preset.notes).map_err(|error| {
            format!(
                "Invalid notes for built-in provider preset {}: {error}",
                preset.name
            )
        })?;
        if !preset.discovery_url.trim().is_empty() {
            crate::ai_config::normalize_discovery_url(&preset.discovery_url).map_err(|error| {
                format!(
                    "Invalid model-list URL for built-in provider preset {}: {error}",
                    preset.name
                )
            })?;
            if !matches!(
                crate::ai_config::supported_interaction_method_from_name(
                    &preset.discovery_protocol
                ),
                Some(AdapterKind::OpenAI | AdapterKind::Anthropic)
            ) {
                return Err(format!(
                    "Invalid model-list protocol for built-in provider preset {}.",
                    preset.name
                ));
            }
        } else if !preset.discovery_protocol.is_empty() {
            return Err(format!(
                "Built-in provider preset {} specifies a model-list protocol without a URL.",
                preset.name
            ));
        }
        if preset.models.iter().any(|model| {
            model.trim().is_empty() || model.len() > crate::ai_config::MAX_MODEL_ID_BYTES
        }) {
            return Err(format!(
                "Invalid model suggestions for built-in provider preset {}.",
                preset.name
            ));
        }
    }
    Ok(presets)
}

/// Discovers model IDs through a configured provider connection. Discovery is
/// advisory: errors are returned for the UI to display and never replace the
/// existing manual/shipped suggestions.
pub async fn discover_models(target: DiscoveryTarget) -> Result<Vec<String>, String> {
    let http = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(std::time::Duration::from_secs(20))
        .build()
        .map_err(|error| format!("Could not initialize model discovery: {error}"))?;
    let models = if target.custom {
        discover_custom_models(&http, target.protocol, &target.url, target.key.as_deref()).await?
    } else {
        let endpoint = Endpoint::from_owned(target.url);
        let auth = target.key.map_or(AuthData::None, AuthData::from_single);
        let client = Client::builder()
            .with_reqwest(http)
            .with_adapter_kind(target.protocol)
            .append_provider_config(target.protocol, ProviderConfig::from((endpoint, auth)))
            .build()
            .map_err(|error| format!("Could not initialize model discovery: {error}"))?;
        client
            .all_model_names(target.protocol, None)
            .await
            .map_err(|error| format!("Could not discover models: {error}"))?
    };
    let mut names = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for model in models {
        let model = model.trim();
        if !model.is_empty()
            && model.len() <= crate::ai_config::MAX_MODEL_ID_BYTES
            && seen.insert(model.to_lowercase())
        {
            names.push(model.to_owned());
        }
    }
    names.sort_by_key(|name| name.to_lowercase());
    Ok(names)
}

#[derive(Deserialize)]
struct ModelListResponse {
    data: Vec<ModelListEntry>,
}

#[derive(Deserialize)]
struct ModelListEntry {
    id: String,
}

/// genai's model listing appends `models` to a base URL; overrides use the exact URL.
/// Revisit using genai when it supports custom model-list endpoints.
async fn discover_custom_models(
    http: &reqwest::Client,
    protocol: AdapterKind,
    url: &str,
    key: Option<&str>,
) -> Result<Vec<String>, String> {
    let request = match protocol {
        AdapterKind::OpenAI => match key {
            Some(key) => http.get(url).bearer_auth(key),
            None => http.get(url),
        },
        AdapterKind::Anthropic => {
            let request = http.get(url).header("anthropic-version", "2023-06-01");
            match key {
                Some(key) => request.header("x-api-key", key),
                None => request,
            }
        }
        _ => return Err("Unsupported model-list protocol.".to_owned()),
    };
    let response = request
        .send()
        .await
        .map_err(|error| format!("Could not request the model list: {error}"))?;
    if !response.status().is_success() {
        return Err(format!(
            "Model-list request failed with HTTP {}.",
            response.status()
        ));
    }
    const MAX_MODEL_LIST_BYTES: usize = 1024 * 1024;
    let mut body = Vec::new();
    let mut stream = response.bytes_stream();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|error| format!("Could not read the model list: {error}"))?;
        if body.len().saturating_add(chunk.len()) > MAX_MODEL_LIST_BYTES {
            return Err("The model-list response is too large.".to_owned());
        }
        body.extend_from_slice(&chunk);
    }
    let response: ModelListResponse = serde_json::from_slice(&body)
        .map_err(|error| format!("Invalid model-list response: {error}"))?;
    Ok(response.data.into_iter().map(|model| model.id).collect())
}

pub fn merge_model_suggestions(
    adapter_kind: AdapterKind,
    discovered: Vec<String>,
) -> Result<Vec<String>, String> {
    let mut models = discovered;
    for preset in built_in_provider_presets()?
        .iter()
        .filter(|preset| preset.adapter_kind == adapter_kind)
    {
        models.extend(preset.models.iter().cloned());
    }
    let mut seen = std::collections::HashSet::new();
    models.retain(|model| seen.insert(model.to_lowercase()));
    Ok(models)
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{
        extract::State,
        http::{HeaderMap, StatusCode},
        response::{IntoResponse, Redirect},
        routing::get,
        Router,
    };
    use std::sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    };
    use tokio::net::TcpListener;

    async fn models_response(State(auth): State<String>) -> impl IntoResponse {
        (
            StatusCode::OK,
            [("x-test-auth", auth)],
            axum::Json(serde_json::json!({
                "data": [
                    {"id": "zeta-model"},
                    {"id": "alpha-model"},
                    {"id": "alpha-model"}
                ]
            })),
        )
            .into_response()
    }

    async fn start_models_server() -> (String, tokio::task::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let app = Router::new()
            .route("/v1/models", get(models_response))
            .with_state("test-key".to_owned());
        let task = tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        (format!("http://{address}/v1/"), task)
    }

    #[test]
    fn built_in_catalog_has_unique_named_provider_presets_and_known_methods() {
        let presets = built_in_provider_presets().unwrap();
        assert!(presets.iter().any(|preset| {
            preset.name == "OpenAI: Chat Completions API"
                && preset.adapter_kind == AdapterKind::OpenAI
        }));
        assert!(presets.iter().any(|preset| {
            preset.name == "OpenAI: Responses API" && preset.adapter_kind == AdapterKind::OpenAIResp
        }));
        let openai_chat = presets
            .iter()
            .find(|preset| preset.name == "OpenAI: Chat Completions API")
            .unwrap();
        let anthropic = presets
            .iter()
            .find(|preset| preset.name == "Anthropic")
            .unwrap();
        assert!(openai_chat.discovery_url.is_empty());
        assert!(openai_chat.discovery_protocol.is_empty());
        assert_eq!(anthropic.api_url, "https://api.anthropic.com/v1/");
        assert!(anthropic.discovery_url.is_empty());
        assert!(anthropic.discovery_protocol.is_empty());
        assert!(presets.iter().all(|preset| !preset.notes.trim().is_empty()));
        assert!(presets
            .iter()
            .all(|preset| preset.api_url.ends_with('/') && !preset.api_url.ends_with("//")));
    }

    #[tokio::test]
    async fn discovery_should_return_sorted_unique_model_ids() {
        let (url, server) = start_models_server().await;

        let models = discover_models(DiscoveryTarget {
            protocol: AdapterKind::OpenAI,
            url,
            custom: false,
            key: Some("test-key".to_owned()),
        })
        .await
        .unwrap();
        server.abort();

        assert_eq!(models, ["alpha-model", "zeta-model"]);
    }

    #[tokio::test]
    async fn default_anthropic_discovery_should_append_models_to_the_base_url() {
        let (url, server) = start_models_server().await;

        let models = discover_models(DiscoveryTarget {
            protocol: AdapterKind::Anthropic,
            url,
            custom: false,
            key: Some("test-key".to_owned()),
        })
        .await
        .unwrap();
        server.abort();

        assert_eq!(models, ["alpha-model", "zeta-model"]);
    }

    #[tokio::test]
    async fn should_discover_at_exact_custom_url_with_selected_protocol() {
        async fn catalog(headers: HeaderMap) -> impl IntoResponse {
            assert_eq!(headers.get("authorization").unwrap(), "Bearer test-key");
            axum::Json(serde_json::json!({"data": [{"id": "deepseek-flash"}]}))
        }
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            axum::serve(listener, Router::new().route("/v1/catalog", get(catalog)))
                .await
                .unwrap();
        });

        let models = discover_models(DiscoveryTarget {
            protocol: AdapterKind::OpenAI,
            url: format!("http://{address}/v1/catalog"),
            custom: true,
            key: Some("test-key".to_owned()),
        })
        .await
        .unwrap();
        server.abort();
        assert_eq!(models, ["deepseek-flash"]);
    }

    #[tokio::test]
    async fn should_use_anthropic_authentication_for_anthropic_discovery() {
        async fn catalog(headers: HeaderMap) -> impl IntoResponse {
            assert_eq!(headers.get("x-api-key").unwrap(), "test-key");
            assert_eq!(headers.get("anthropic-version").unwrap(), "2023-06-01");
            assert!(headers.get("authorization").is_none());
            axum::Json(serde_json::json!({"data": [{"id": "test-model"}]}))
        }
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            axum::serve(listener, Router::new().route("/catalog", get(catalog)))
                .await
                .unwrap();
        });

        let models = discover_models(DiscoveryTarget {
            protocol: AdapterKind::Anthropic,
            url: format!("http://{address}/catalog"),
            custom: true,
            key: Some("test-key".to_owned()),
        })
        .await
        .unwrap();
        server.abort();
        assert_eq!(models, ["test-model"]);
    }

    #[tokio::test]
    async fn should_not_forward_discovery_credentials_through_redirects() {
        async fn redirected() -> Redirect {
            Redirect::temporary("/destination")
        }
        async fn destination(State(reached): State<Arc<AtomicBool>>) -> &'static str {
            reached.store(true, Ordering::SeqCst);
            r#"{"data":[]}"#
        }
        let reached = Arc::new(AtomicBool::new(false));
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let server = tokio::spawn({
            let reached = reached.clone();
            async move {
                let app = Router::new()
                    .route("/custom", get(redirected))
                    .route("/v1/models", get(redirected))
                    .route("/destination", get(destination))
                    .with_state(reached);
                axum::serve(listener, app).await.unwrap();
            }
        });
        for (url, custom) in [
            (format!("http://{address}/custom"), true),
            (format!("http://{address}/v1/"), false),
        ] {
            let result = discover_models(DiscoveryTarget {
                protocol: AdapterKind::Anthropic,
                url,
                custom,
                key: Some("test-key".to_owned()),
            })
            .await;
            assert!(result.is_err());
        }
        server.abort();
        assert!(!reached.load(Ordering::SeqCst));
    }

    #[test]
    fn merging_should_preserve_discovered_models_and_add_provider_suggestions() {
        let models =
            merge_model_suggestions(AdapterKind::OpenAI, vec!["custom-model".to_owned()]).unwrap();

        assert_eq!(models.first().map(String::as_str), Some("custom-model"));
        assert!(models.len() > 1);
    }
}
