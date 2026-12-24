use super::*;
use crate::ai_config::{ManagementDraft, ManagementKind};

#[derive(Deserialize)]
pub(super) struct ApplyForm {
    draft: String,
    action: String,
}

pub(super) fn page(
    app: &CompanionApp,
    kind: ManagementKind,
    open: Option<&str>,
    saved: bool,
    close: bool,
) -> Response {
    let snapshot = match app.ai.configurations.management_snapshot(kind) {
        Ok(snapshot) => snapshot,
        Err(error) => return error_response(StatusCode::SERVICE_UNAVAILABLE, &error),
    };
    if kind == ManagementKind::Accounts
        && open.is_some_and(|id| !snapshot.accounts.iter().any(|a| a.id == id))
    {
        return error_response(StatusCode::NOT_FOUND, "Provider account was not found.");
    }
    let providers = match built_in_providers() {
        Ok(providers) => providers,
        Err(error) => return error_response(StatusCode::INTERNAL_SERVER_ERROR, &error),
    };
    let currency_symbol = match app.settings.currency_symbol() {
        Ok(symbol) => symbol,
        Err(error) => return error_response(StatusCode::SERVICE_UNAVAILABLE, &error),
    };
    fragment_response(
        StatusCode::OK,
        templates::render_management(snapshot, &providers, open, saved, close, &currency_symbol),
        "management",
    )
}

fn error_response(status: StatusCode, error: &str) -> Response {
    let rendered = templates::render_management_error(error)
        .map(|html| as_partial(&html, "#management-error", "innerHTML"));
    fragment_response(status, rendered, "management error")
}

pub(super) async fn apply(
    State(app): State<Arc<CompanionApp>>,
    Path(kind): Path<ManagementKind>,
    headers: HeaderMap,
    Form(form): Form<ApplyForm>,
) -> Response {
    if let Err(status) = validate_local_origin(&headers) {
        return error_response(status, "Request origin not allowed.");
    }
    if !matches!(form.action.as_str(), "apply" | "ok") {
        return error_response(StatusCode::BAD_REQUEST, "Choose Apply or OK.");
    }
    let draft: ManagementDraft = match serde_json::from_str(&form.draft) {
        Ok(draft) => draft,
        Err(_) => {
            return error_response(
                StatusCode::BAD_REQUEST,
                "The draft could not be read. Check the fields and try again.",
            )
        }
    };
    let worker = app.clone();
    match tokio::task::spawn_blocking(move || {
        worker.ai.configurations.apply_management(kind, draft)
    })
    .await
    {
        Ok(Ok(())) => {
            let rendered: Result<String, RenderError> = (|| {
                let snapshot = app
                    .ai
                    .configurations
                    .management_snapshot(kind)
                    .map_err(|e| RenderError::new(&e))?;
                let providers = built_in_providers().map_err(|e| RenderError::new(&e))?;
                let currency_symbol = app
                    .settings
                    .currency_symbol()
                    .map_err(|e| RenderError::new(&e))?;
                let list = templates::render_management(
                    snapshot,
                    &providers,
                    None,
                    true,
                    form.action == "ok",
                    &currency_symbol,
                )?;
                let (profiles, active_id) = app
                    .ai
                    .configurations
                    .list()
                    .map_err(|e| RenderError::new(&e))?;
                let items: Vec<_> = profiles
                    .iter()
                    .map(|p| ConfigurationListItem::from_configuration(p, false))
                    .collect();
                let model_selector =
                    templates::render_active_configuration(&items, active_id.as_deref(), true)?;
                let (personas, global_id) = app
                    .ai
                    .configurations
                    .list_personas()
                    .map_err(|e| RenderError::new(&e))?;
                let persona_selector = templates::render_persona_selector(
                    &personas,
                    global_id.as_deref(),
                    &app.lifecycle(),
                    "",
                )?;
                Ok(format!(
                    "{model_selector}{}{list}",
                    as_partial(&persona_selector, "#persona-selector", "innerHTML")
                ))
            })();
            match rendered {
                Ok(html) => {
                    fragment_response(StatusCode::OK, Ok(html), "saved management settings")
                }
                Err(error) => {
                    tracing::error!(%error, "Management settings saved but response rendering failed");
                    error_response(StatusCode::INTERNAL_SERVER_ERROR, "Changes were saved, but the dialog could not refresh. Close and reopen it before making further changes.")
                }
            }
        }
        Ok(Err(error)) => error_response(StatusCode::CONFLICT, &error),
        Err(error) => {
            tracing::error!(%error, "Management save task failed");
            error_response(StatusCode::INTERNAL_SERVER_ERROR, "Could not confirm the save. Your drafts are still here; reopen the dialog to check saved settings.")
        }
    }
}

pub(super) async fn keys_page(
    State(app): State<Arc<CompanionApp>>,
    headers: HeaderMap,
) -> Response {
    if !is_htmx_request(&headers) {
        return management_redirect("/ai-keys", None);
    }
    vary_management_response(keys_response(app, "", "").await)
}

async fn keys_response(app: Arc<CompanionApp>, message: &str, error: &str) -> Response {
    let result =
        tokio::task::spawn_blocking(move || app.ai.configurations.list_credentials()).await;
    match result {
        Ok(Ok(credentials)) => fragment_response(
            if error.is_empty() {
                StatusCode::OK
            } else {
                StatusCode::BAD_REQUEST
            },
            templates::render_api_keys(&credentials, message, error),
            "API keys",
        ),
        Ok(Err(error)) => fragment_response(
            StatusCode::SERVICE_UNAVAILABLE,
            templates::render_api_keys(&[], "", &error),
            "API keys",
        ),
        Err(error) => {
            tracing::error!(%error, "Credential listing task failed");
            fragment_response(
                StatusCode::SERVICE_UNAVAILABLE,
                templates::render_api_keys(
                    &[],
                    "",
                    "Could not list keys. Close and reopen the dialog to try again.",
                ),
                "API keys",
            )
        }
    }
}

pub(super) async fn save_key(
    State(app): State<Arc<CompanionApp>>,
    Path(id): Path<String>,
    headers: HeaderMap,
    Form(form): Form<ApiKeyForm>,
) -> Response {
    if let Err(status) = validate_local_origin(&headers) {
        return key_error_response(status, "Request origin not allowed.");
    }
    let worker = app.clone();
    let credential_id = id.clone();
    let result = tokio::task::spawn_blocking(move || {
        worker
            .ai
            .configurations
            .save_account_api_key(&credential_id, &form.api_key)
    })
    .await;
    key_result(app, &id, result, "API key saved.").await
}

pub(super) async fn delete_key(
    State(app): State<Arc<CompanionApp>>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    if let Err(status) = validate_local_origin(&headers) {
        return key_error_response(status, "Request origin not allowed.");
    }
    let worker = app.clone();
    let credential_id = id.clone();
    let result = tokio::task::spawn_blocking(move || {
        worker
            .ai
            .configurations
            .forget_account_api_key(&credential_id)
    })
    .await;
    key_result(app, &id, result, "API key deleted.").await
}

async fn key_result(
    app: Arc<CompanionApp>,
    id: &str,
    result: Result<Result<(), String>, tokio::task::JoinError>,
    message: &str,
) -> Response {
    let error = match result {
        Ok(Ok(())) => String::new(),
        Ok(Err(error)) => error,
        Err(error) => {
            tracing::error!(%error, "Credential update task failed");
            "Could not confirm the key change. Check its saved status before retrying.".to_owned()
        }
    };
    let listing =
        tokio::task::spawn_blocking(move || app.ai.configurations.list_credentials()).await;
    match listing {
        Ok(Ok(credentials)) => {
            if let Some(credential) = credentials.iter().find(|c| c.id == id) {
                fragment_response(
                    if error.is_empty() {
                        StatusCode::OK
                    } else {
                        StatusCode::BAD_REQUEST
                    },
                    templates::render_api_key(
                        credential,
                        if error.is_empty() { message } else { "" },
                        &error,
                    ),
                    "API key",
                )
            } else if error.is_empty() {
                fragment_response(
                    StatusCode::OK,
                    templates::render_deleted_api_key(id),
                    "deleted API key",
                )
            } else {
                key_error_response(StatusCode::SERVICE_UNAVAILABLE, &error)
            }
        }
        Ok(Err(error)) => key_error_response(
            StatusCode::SERVICE_UNAVAILABLE,
            &format!("The key change could not be confirmed because listing keys failed. {error}"),
        ),
        Err(error) => {
            tracing::error!(%error, "Credential listing task failed after an update");
            key_error_response(
                StatusCode::SERVICE_UNAVAILABLE,
                "Could not confirm the key change. Close and reopen API keys before retrying.",
            )
        }
    }
}

fn key_error_response(status: StatusCode, error: &str) -> Response {
    fragment_response(
        status,
        templates::render_management_error(error)
            .map(|html| as_partial(&html, "#api-keys-status", "innerHTML")),
        "API key error",
    )
}
