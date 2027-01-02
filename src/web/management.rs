use super::*;
use crate::ai_config::{ManagementDraft, ManagementKind, ProviderDraft};
use axum::Json;

#[derive(Deserialize)]
pub(super) struct ApplyForm {
    draft: String,
}

fn page_name(kind: ManagementKind) -> &'static str {
    match kind {
        ManagementKind::Personas => "personas",
        ManagementKind::Providers => "providers",
        ManagementKind::Models => "models",
    }
}

fn hash(parts: &[&str]) -> String {
    use std::hash::{Hash as _, Hasher as _};
    let mut hasher = std::hash::DefaultHasher::new();
    parts.hash(&mut hasher);
    format!("{:016x}", hasher.finish())
}

/// Identifies what each collection page shows, so an open page can tell
/// whether it is out of date.
pub(super) fn revisions(
    app: &CompanionApp,
) -> Result<std::collections::BTreeMap<&'static str, String>, String> {
    let mut revisions = std::collections::BTreeMap::new();
    for kind in [
        ManagementKind::Personas,
        ManagementKind::Providers,
        ManagementKind::Models,
    ] {
        revisions.insert(page_name(kind), list_revision(app, kind)?);
    }
    // The API keys page lists the providers. Saved keys change only there.
    revisions.insert("keys", revisions["providers"].clone());
    Ok(revisions)
}

fn list_revision(app: &CompanionApp, kind: ManagementKind) -> Result<String, String> {
    let snapshot = app.ai.configurations.management_snapshot(kind)?;
    // What the list shows besides the values it edits.
    let extra = match kind {
        ManagementKind::Models => app.settings.currency_symbol()?,
        ManagementKind::Providers => snapshot
            .providers
            .iter()
            .map(|provider| format!("{}:{};", provider.id, provider.profile_count))
            .collect(),
        ManagementKind::Personas => String::new(),
    };
    Ok(hash(&[&snapshot.baseline, &extra]))
}

fn render_list(app: &CompanionApp, kind: ManagementKind) -> Result<String, RenderError> {
    let error = |error: String| RenderError::new(&error);
    let snapshot = app
        .ai
        .configurations
        .management_snapshot(kind)
        .map_err(error)?;
    let presets = built_in_provider_presets().map_err(error)?;
    let currency_symbol = app.settings.currency_symbol().map_err(error)?;
    let revision = list_revision(app, kind).map_err(error)?;
    templates::render_management(snapshot, &presets, &currency_symbol, revision)
}

pub(super) fn page(app: &CompanionApp, kind: ManagementKind) -> Response {
    fragment_response(StatusCode::OK, render_list(app, kind), "management")
}

fn error_response(kind: ManagementKind, status: StatusCode, error: &str) -> Response {
    let target = format!("#management-error-{}", page_name(kind));
    let rendered = templates::render_management_error(error)
        .map(|html| as_partial(&html, &target, "innerHTML"));
    fragment_response(status, rendered, "management error")
}

pub(super) async fn apply(
    State(app): State<Arc<CompanionApp>>,
    Path(kind): Path<ManagementKind>,
    headers: HeaderMap,
    Form(form): Form<ApplyForm>,
) -> Response {
    if let Err(status) = validate_local_origin(&headers) {
        return error_response(kind, status, "Request origin not allowed.");
    }
    let draft: ManagementDraft = match serde_json::from_str(&form.draft) {
        Ok(draft) => draft,
        Err(_) => {
            return error_response(
                kind,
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
            app.enforce_budget_policy();
            app.clear_resolved_budget_dialog();
            match render_list(&app, kind) {
                Ok(html) => {
                    fragment_response(StatusCode::OK, Ok(html), "saved management settings")
                }
                Err(error) => {
                    tracing::error!(%error, "Management settings saved but response rendering failed");
                    error_response(kind, StatusCode::INTERNAL_SERVER_ERROR, "Changes were saved, but this page could not refresh. Close and reopen Settings before making further changes.")
                }
            }
        }
        Ok(Err(error)) => error_response(kind, StatusCode::CONFLICT, &error),
        Err(error) => {
            tracing::error!(%error, "Management save task failed");
            error_response(kind, StatusCode::INTERNAL_SERVER_ERROR, "Could not confirm the save. Your drafts are still here; choose Revert page to load the saved settings.")
        }
    }
}

#[derive(Default, serde::Serialize)]
struct AddedProvider {
    id: String,
    error: String,
}

/// Saves a provider from the New provider dialog at once, unlike the Providers page.
pub(super) async fn add_provider(
    State(app): State<Arc<CompanionApp>>,
    headers: HeaderMap,
    Form(form): Form<ApplyForm>,
) -> Response {
    let refuse = |status: StatusCode, error: &str| {
        let error = error.to_owned();
        (
            status,
            Json(AddedProvider {
                error,
                ..Default::default()
            }),
        )
            .into_response()
    };
    if let Err(status) = validate_local_origin(&headers) {
        return refuse(status, "Request origin not allowed.");
    }
    let Ok(draft) = serde_json::from_str::<ProviderDraft>(&form.draft) else {
        return refuse(
            StatusCode::BAD_REQUEST,
            "The provider could not be read. Check the fields and try again.",
        );
    };
    match tokio::task::spawn_blocking(move || app.ai.configurations.add_provider(draft)).await {
        Ok(Ok(id)) => Json(AddedProvider {
            id,
            ..Default::default()
        })
        .into_response(),
        Ok(Err(error)) => refuse(StatusCode::CONFLICT, &error),
        Err(error) => {
            tracing::error!(%error, "Provider creation task failed");
            refuse(
                StatusCode::INTERNAL_SERVER_ERROR,
                "Could not confirm the save. Check the Providers page before trying again.",
            )
        }
    }
}

pub(super) async fn keys_page(
    State(app): State<Arc<CompanionApp>>,
    headers: HeaderMap,
) -> Response {
    if !is_htmx_request(&headers) {
        return management_redirect("keys");
    }
    vary_management_response(keys_response(app, "", "").await)
}

async fn keys_response(app: Arc<CompanionApp>, message: &str, error: &str) -> Response {
    // Taken before listing, so a change in between causes one more refresh.
    let revision = list_revision(&app, ManagementKind::Providers).unwrap_or_default();
    let result =
        tokio::task::spawn_blocking(move || app.ai.configurations.list_credentials()).await;
    match result {
        Ok(Ok(credentials)) => fragment_response(
            if error.is_empty() {
                StatusCode::OK
            } else {
                StatusCode::BAD_REQUEST
            },
            templates::render_api_keys(&credentials, message, error, &revision),
            "API keys",
        ),
        Ok(Err(error)) => fragment_response(
            StatusCode::SERVICE_UNAVAILABLE,
            templates::render_api_keys(&[], "", &error, &revision),
            "API keys",
        ),
        Err(error) => {
            tracing::error!(%error, "Credential listing task failed");
            fragment_response(
                StatusCode::SERVICE_UNAVAILABLE,
                templates::render_api_keys(
                    &[],
                    "",
                    "Could not list keys. Close and reopen Settings to try again.",
                    &revision,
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
            .save_provider_api_key(&credential_id, &form.api_key)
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
            .forget_provider_api_key(&credential_id)
    })
    .await;
    key_result(app, &id, result, "API key deleted.").await
}

/// Deletes the selected orphaned keys and returns the refreshed API keys section.
/// Checkboxes submit repeated `id` fields, which serde_urlencoded cannot map to a
/// Vec, so the form body is parsed directly.
pub(super) async fn delete_unassigned_keys(
    State(app): State<Arc<CompanionApp>>,
    headers: HeaderMap,
    body: String,
) -> Response {
    if let Err(status) = validate_local_origin(&headers) {
        return key_error_response(status, "Request origin not allowed.");
    }
    let ids: Vec<String> = url::form_urlencoded::parse(body.as_bytes())
        .filter(|(name, _)| name == "id")
        .map(|(_, value)| value.into_owned())
        .collect();
    if ids.is_empty() {
        return key_error_response(
            StatusCode::BAD_REQUEST,
            "Choose at least one unassigned API key to delete.",
        );
    }
    let worker = app.clone();
    let result = tokio::task::spawn_blocking(move || {
        worker.ai.configurations.forget_unassigned_api_keys(&ids)
    })
    .await;
    let (message, error) = match result {
        Ok(Ok(count)) => (
            format!(
                "Deleted {count} unassigned API key{}.",
                if count == 1 { "" } else { "s" }
            ),
            String::new(),
        ),
        Ok(Err(error)) => (String::new(), error),
        Err(error) => {
            tracing::error!(%error, "Unassigned API key deletion task failed");
            (
                String::new(),
                "Could not confirm the key change. Check the remaining keys before retrying."
                    .to_owned(),
            )
        }
    };
    keys_response(app, &message, &error).await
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
                "Could not confirm the key change. Close and reopen Settings before retrying.",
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
