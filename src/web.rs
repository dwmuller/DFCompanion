mod inspection;
mod templates;

use std::{
    convert::Infallible,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc,
    },
    time::Instant,
};

use axum::{
    body::Body,
    extract::{DefaultBodyLimit, Form, Path, Query, State},
    http::{header, HeaderMap, HeaderValue, Request, StatusCode},
    middleware::{self, Next},
    response::{
        sse::{Event, KeepAlive},
        Html, IntoResponse, Response, Sse,
    },
    routing::{get, post, put},
    Router,
};
use futures_util::{stream::BoxStream, StreamExt as _};
use serde::{Deserialize, Serialize};
use tokio::sync::broadcast::error::RecvError;

use crate::ai_config::{AccountSettingsInput, ModelSettingsInput, TokenBudget};
use crate::{
    ai_config::{
        supported_interaction_method_from_name, AiConfiguration, ConfigurationRepository,
        ReasoningMode,
    },
    ai_providers::{self, built_in_providers},
    app::CompanionApp,
    notifications::{DisplayMessage, DisplayMessageKind, HistoryEvent, InputState, NotificationId},
    web::templates::{render_configuration_form_error, ConfigurationListItem, RenderError},
};

const HTTP_ORIGIN: &str = "http://127.0.0.1:3000";
const HTTP_HOST: &str = "127.0.0.1:3000";
const PLUGIN_SESSION_HEADER: &str = "x-dfcompanion-session";
const NO_PLUGIN_SESSION: &str = "none";

#[derive(Deserialize)]
struct ChatForm {
    message: String,
}

#[derive(Deserialize)]
struct RollbackForm {
    /// The current contents of the chat editor, from `hx-include`.
    message: String,
}

#[derive(Deserialize)]
struct ModelSettingsForm {
    account_id: Option<String>,
    name: String,
    model_id: String,
    context_window_tokens: u32,
    max_output_tokens: u32,
    #[serde(default = "default_reasoning_mode_form")]
    reasoning_mode: String,
}

#[derive(Deserialize)]
struct PersonaForm {
    name: String,
    persona_text: String,
}

#[derive(Deserialize)]
struct PersonaSelectionForm {
    id: String,
}

#[derive(Deserialize)]
struct AccountsPageQuery {
    open: Option<String>,
}

#[derive(Deserialize)]
struct PauseForm {
    paused: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AccountForm {
    name: String,
    interaction_method: String,
    url: String,
    original_method: Option<String>,
    original_url: Option<String>,
    confirm_connection_change: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AccountSettingsForm {
    name: String,
    interaction_method: String,
    url: String,
    original_method: String,
    original_url: String,
    confirm_connection_change: Option<String>,
    discovery_url: String,
    discovery_protocol: String,
    confirm_external: Option<String>,
    confirm_shared: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AccountModelForm {
    name: String,
    model_id: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SharedAccountForm {
    name: String,
    model_id: String,
}

fn default_reasoning_mode_form() -> String {
    ReasoningMode::Default.name().to_owned()
}

#[derive(Deserialize)]
struct ModelDiscoveryForm {
    interaction_method: Option<String>,
    url: Option<String>,
    account_id: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DiscoverySettingsForm {
    url: String,
    protocol: String,
    confirm_external: Option<String>,
    confirm_shared: Option<String>,
    original_method: String,
    original_url: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ApiKeyForm {
    api_key: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SelectConfigurationForm {
    id: String,
}

#[derive(Serialize)]
struct PluginEventResult {
    status: &'static str,
    message: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PluginUrgentAnnouncement {
    id: i64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PluginCheckin {
    date: String,
    tick: u64,
    revision: u32,
}

/// A game loading-state push from the DFHack plugin.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PluginLifecycle {
    world_loaded: bool,
    map_loaded: bool,
    fortress_name: String,
    session_id: Option<String>,
    #[serde(default)]
    fortress_persona_id: Option<String>,
    #[serde(default)]
    checkin: Option<crate::game_state::CheckinSettings>,
}

/// Emits INFO tracing for HTTP requests and responses when enabled by `--trace-http`.
pub fn with_request_tracing(router: Router) -> Router {
    use tower_http::trace::{DefaultMakeSpan, DefaultOnRequest, DefaultOnResponse, TraceLayer};
    use tracing::Level;

    router.layer(
        TraceLayer::new_for_http()
            .make_span_with(DefaultMakeSpan::new().level(Level::INFO))
            .on_request(DefaultOnRequest::new().level(Level::INFO))
            .on_response(DefaultOnResponse::new().level(Level::INFO)),
    )
}

pub fn router(app: Arc<CompanionApp>) -> Router {
    Router::new()
        .nest(
            "/api/inspect",
            Router::new()
                .route("/activity", get(inspection::activity))
                .route("/operations/:id", get(inspection::operation))
                .route("/tools", get(inspection::tools))
                .route(
                    "/query",
                    post(inspection::query).layer(DefaultBodyLimit::max(16_384)),
                )
                .layer(middleware::from_fn(inspection::guard)),
        )
        .route("/", get(index))
        .route("/ai-configurations", get(configurations_page))
        .route("/ai-accounts", get(accounts_page))
        .route("/ai-personas", get(personas_page).post(create_persona))
        .route("/knowledge", get(knowledge_page))
        .route("/ai-personas/global", post(select_global_persona))
        .route(
            "/fragments/navigation/models",
            get(navigation_models).put(select_navigation_model),
        )
        .route("/fragments/navigation/accounts", get(navigation_accounts))
        .route(
            "/fragments/navigation/personas",
            get(navigation_personas).post(select_navigation_persona),
        )
        .route(
            "/fragments/navigation/fortress-personas",
            get(navigation_fortress_personas),
        )
        .route("/ai-personas/fortress", post(select_fortress_persona))
        .route("/ai-personas/:id", post(update_persona).put(update_persona))
        .route(
            "/ai-personas/:id/delete",
            post(delete_persona).delete(delete_persona),
        )
        .route(
            "/fragments/ai-accounts",
            post(create_account_fragment).layer(DefaultBodyLimit::max(8_192)),
        )
        .route(
            "/fragments/ai-accounts/:id",
            get(edit_account_fragment)
                .put(update_account_fragment)
                .delete(delete_account_fragment)
                .layer(DefaultBodyLimit::max(8_192)),
        )
        .route(
            "/fragments/ai-accounts/:id/closed",
            get(closed_account_fragment),
        )
        .route(
            "/fragments/ai-accounts/:id/settings",
            put(update_account_settings_fragment).layer(DefaultBodyLimit::max(8_192)),
        )
        .route(
            "/fragments/ai-accounts/:id/key",
            put(save_account_key_fragment)
                .delete(forget_account_key_fragment)
                .layer(DefaultBodyLimit::max(8_192)),
        )
        .route(
            "/fragments/ai-accounts/:id/models",
            post(create_account_model_fragment).layer(DefaultBodyLimit::max(65_536)),
        )
        .route(
            "/fragments/ai-accounts/:id/discovery",
            get(reload_account_discovery_fragment)
                .put(save_account_discovery_fragment)
                .layer(DefaultBodyLimit::max(8_192)),
        )
        .route("/chat", post(chat))
        .route("/chat/resume", post(resume_chat))
        .route("/api/companion-pause", put(set_companion_pause))
        .route(
            "/fragments/ai-personas/fortress",
            post(select_fortress_persona_fragment),
        )
        .route("/conversation.md", get(copy_conversation))
        .route("/rollback/:id", post(rollback))
        .route(
            "/fragments/ai-configurations",
            get(configuration_list_fragment),
        )
        .route(
            "/fragments/ai-configurations/new",
            get(new_configuration_form_fragment).post(create_configuration_fragment),
        )
        .route(
            "/fragments/ai-configurations/new/closed",
            get(closed_new_configuration_form_fragment),
        )
        .route(
            "/fragments/ai-configurations/:id",
            get(edit_configuration_form_fragment)
                .put(update_configuration_fragment)
                .delete(delete_configuration),
        )
        .route(
            "/fragments/ai-configurations/:id/closed",
            get(closed_configuration_summary_fragment),
        )
        .route(
            "/fragments/ai-configurations/:id/shared-model",
            post(create_shared_model_fragment).layer(DefaultBodyLimit::max(8_192)),
        )
        .route(
            "/fragments/ai-configurations/active",
            get(active_configuration_fragment)
                .put(select_configuration_fragment)
                .layer(DefaultBodyLimit::max(8_192)),
        )
        .route("/api/ai-providers", get(list_providers))
        .route(
            "/fragments/ai-configurations/:id/models",
            post(discover_configuration_models),
        )
        .route(
            "/api/plugin/checkin",
            post(plugin_checkin)
                .layer(DefaultBodyLimit::max(2_048))
                .layer(middleware::from_fn_with_state(
                    app.clone(),
                    validate_plugin_session,
                )),
        )
        .route(
            "/api/plugin/urgent-announcement",
            post(plugin_urgent_announcement)
                .layer(DefaultBodyLimit::max(2_048))
                .layer(middleware::from_fn_with_state(
                    app.clone(),
                    validate_plugin_session,
                )),
        )
        .route(
            "/api/plugin/lifecycle",
            post(plugin_lifecycle)
                .layer(DefaultBodyLimit::max(4_096))
                .layer(middleware::from_fn_with_state(
                    app.clone(),
                    validate_plugin_session,
                )),
        )
        .route("/ui-events", get(ui_events))
        .route("/api/automatic-turns", put(set_automatic_turns))
        .route("/api/checkin", put(set_checkin))
        .route("/assets/app.js", get(app_script))
        .route("/assets/navigation.js", get(navigation_script))
        .route("/assets/hx-sse.min.js", get(htmx_sse_script))
        .route("/assets/htmx.min.js", get(htmx_script))
        .route("/assets/ai-configurations.js", get(configuration_script))
        .route("/assets/style.css", get(stylesheet))
        .layer(middleware::from_fn(validate_local_request))
        .with_state(app)
}

async fn plugin_urgent_announcement(
    State(app): State<Arc<CompanionApp>>,
    headers: HeaderMap,
    axum::Json(announcement): axum::Json<PluginUrgentAnnouncement>,
) -> Response {
    if let Some(error) = reject_browser_requests(&headers) {
        return error;
    }
    let Some(session_id) = plugin_session(&headers).filter(|id| *id != NO_PLUGIN_SESSION) else {
        return plugin_event_response(
            StatusCode::BAD_REQUEST,
            "rejected",
            "A fortress session is required.",
        );
    };
    if announcement.id < 0 {
        return plugin_event_response(
            StatusCode::BAD_REQUEST,
            "rejected",
            "Invalid announcement ID.",
        );
    }
    match app.submit_urgent_announcement(session_id, announcement.id) {
        Ok(()) => plugin_event_response(StatusCode::OK, "accepted", "Announcement accepted."),
        Err(error) => plugin_event_response(StatusCode::SERVICE_UNAVAILABLE, "unavailable", &error),
    }
}

async fn plugin_checkin(
    State(app): State<Arc<CompanionApp>>,
    headers: HeaderMap,
    axum::Json(checkin): axum::Json<PluginCheckin>,
) -> Response {
    if let Some(error) = reject_browser_requests(&headers) {
        return error;
    }
    let Some(session_id) = plugin_session(&headers).filter(|id| *id != NO_PLUGIN_SESSION) else {
        return plugin_event_response(
            StatusCode::BAD_REQUEST,
            "rejected",
            "A fortress session is required.",
        );
    };
    if checkin.date.len() > 32
        || !checkin.date.contains(':')
        || crate::game_state::validate_game_date(&checkin.date).is_err()
    {
        return plugin_event_response(
            StatusCode::BAD_REQUEST,
            "rejected",
            "Invalid check-in date.",
        );
    }
    match app.submit_checkin(session_id, checkin.revision, checkin.tick, checkin.date) {
        Ok(()) => plugin_event_response(StatusCode::OK, "accepted", "Check-in accepted."),
        Err(error) => plugin_event_response(StatusCode::SERVICE_UNAVAILABLE, "unavailable", &error),
    }
}

fn plugin_session(headers: &HeaderMap) -> Option<&str> {
    let mut values = headers.get_all(PLUGIN_SESSION_HEADER).iter();
    let value = values.next()?.to_str().ok()?;
    if values.next().is_some()
        || value.len() > 64
        || value.is_empty()
        || !value
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit() || byte == b'-')
            && value != NO_PLUGIN_SESSION
    {
        return None;
    }
    Some(value)
}

async fn validate_plugin_session(
    State(app): State<Arc<CompanionApp>>,
    request: Request<Body>,
    next: Next,
) -> Response {
    if let Some(error) = reject_browser_requests(request.headers()) {
        return error;
    }
    let status = app.lifecycle();
    let expected = if status.state == crate::game_state::LifecycleState::MapLoaded {
        let Some(session_id) = status.session_id.as_deref() else {
            app.request_lifecycle_resync();
            return plugin_event_response(
                StatusCode::SERVICE_UNAVAILABLE,
                "unavailable",
                "The loaded fortress has no session; resynchronization was requested.",
            );
        };
        session_id
    } else {
        NO_PLUGIN_SESSION
    };
    let mut response = match plugin_session(request.headers()) {
        None => plugin_event_response(
            StatusCode::BAD_REQUEST,
            "rejected",
            "A valid DFCompanion session header is required.",
        ),
        Some(actual) if actual != expected => {
            app.request_lifecycle_resync();
            tracing::warn!(
                actual_session_id = actual,
                expected_session_id = expected,
                "DFHack plugin session mismatch"
            );
            plugin_event_response(
                StatusCode::CONFLICT,
                "session_mismatch",
                "The fortress session is being resynchronized; retry this request.",
            )
        }
        Some(_) => next.run(request).await,
    };
    match HeaderValue::from_str(expected) {
        Ok(value) => {
            response.headers_mut().insert(PLUGIN_SESSION_HEADER, value);
        }
        Err(error) => {
            tracing::error!(error = %error, "Invalid current plugin session header");
            return plugin_event_response(
                StatusCode::INTERNAL_SERVER_ERROR,
                "unavailable",
                "The current fortress session is invalid.",
            );
        }
    }
    response
}

fn plugin_event_response(status_code: StatusCode, status: &'static str, message: &str) -> Response {
    (
        status_code,
        axum::Json(PluginEventResult {
            status,
            message: message.to_owned(),
        }),
    )
        .into_response()
}

/// Handles game loading-state pushes from the DFHack plugin.
async fn plugin_lifecycle(
    State(app): State<Arc<CompanionApp>>,
    headers: HeaderMap,
    axum::Json(payload): axum::Json<PluginLifecycle>,
) -> impl IntoResponse {
    if let Some(error) = reject_browser_requests(&headers) {
        return error;
    }
    let Some(session) = plugin_session(&headers) else {
        return plugin_event_response(StatusCode::BAD_REQUEST, "rejected", "Invalid session.");
    };
    let session_id = (session != NO_PLUGIN_SESSION).then(|| session.to_owned());
    let snapshot = crate::game_state::LifecycleSnapshot {
        world_loaded: payload.world_loaded,
        map_loaded: payload.map_loaded,
        fortress_name: payload.fortress_name,
        session_id: session_id.clone(),
        fortress_persona_id: payload.fortress_persona_id,
        checkin: payload.checkin,
    };
    if payload.map_loaded != session_id.is_some()
        || payload.session_id != session_id
        || payload.map_loaded && !payload.world_loaded
        || snapshot.validate().is_err()
    {
        return plugin_event_response(
            StatusCode::BAD_REQUEST,
            "rejected",
            "Lifecycle state does not match the fortress session.",
        );
    }
    match app.observe_lifecycle(snapshot) {
        Ok(()) => plugin_event_response(StatusCode::OK, "accepted", "Game state accepted."),
        Err(error) => plugin_event_response(StatusCode::SERVICE_UNAVAILABLE, "unavailable", &error),
    }
}
fn render_error_response(what: &str, error: RenderError) -> Response {
    eprintln!("Could not render {what}: {error}");
    (
        StatusCode::INTERNAL_SERVER_ERROR,
        format!("Could not render {what}."),
    )
        .into_response()
}

fn configuration_items(
    repository: &ConfigurationRepository,
) -> Result<(Vec<ConfigurationListItem>, Option<String>), RenderError> {
    let (configurations, active_id) = repository
        .list()
        .map_err(|error| RenderError::new(&error.to_string()))?;

    let items = configurations
        .into_iter()
        .map(|configuration| {
            let api_key_saved = repository
                .has_api_key(&configuration.id)
                .map_err(|error| RenderError::new(&error.to_string()))?;
            let account_name = repository
                .account_name_for_profile(&configuration.id)
                .map_err(|error| RenderError::new(&error))?;

            Ok(ConfigurationListItem::from_configuration(
                &configuration,
                account_name,
                api_key_saved,
            ))
        })
        .collect::<Result<Vec<_>, RenderError>>()?;
    Ok((items, active_id))
}

/// Handles GET requests for the index page.
async fn index(State(app): State<Arc<CompanionApp>>) -> Response {
    match (
        configuration_items(&app.ai.configurations),
        app.ai.configurations.list_personas(),
    ) {
        (Ok((items, active_id)), Ok((personas, global_id))) => fragment_response(
            StatusCode::OK,
            templates::render_index(
                &items,
                active_id.as_deref(),
                app.chat_state(),
                &app.lifecycle(),
                &personas,
                global_id.as_deref(),
            ),
            "page",
        ),
        (Err(err), _) => render_error_response("index", err),
        (_, Err(err)) => render_error_response("index", RenderError::new(&err)),
    }
}

/// Handles GET requests for the AI configurations page.
async fn configurations_page(State(app): State<Arc<CompanionApp>>) -> Response {
    match configuration_items(&app.ai.configurations) {
        Ok((items, active_id)) => fragment_response(
            StatusCode::OK,
            templates::render_configurations_page(&items, active_id.as_deref()),
            "page",
        ),
        Err(err) => render_error_response("configurations page", err),
    }
}

async fn accounts_page(
    State(app): State<Arc<CompanionApp>>,
    Query(query): Query<AccountsPageQuery>,
) -> Response {
    static NEXT_REQUEST: AtomicU64 = AtomicU64::new(1);
    let _span = tracing::debug_span!(
        target: "dfcompanion::account_timing",
        "accounts_page",
        request = NEXT_REQUEST.fetch_add(1, Ordering::Relaxed)
    )
    .entered();
    let started = Instant::now();
    let response = (|| {
        let providers = match built_in_providers() {
            Ok(providers) => providers,
            Err(error) => return (StatusCode::INTERNAL_SERVER_ERROR, error).into_response(),
        };
        let accounts = match app.ai.configurations.list_accounts() {
            Ok(accounts) => accounts,
            Err(error) => return (StatusCode::SERVICE_UNAVAILABLE, error).into_response(),
        };
        let items = accounts
            .into_iter()
            .map(templates::AccountListItem::from_account)
            .collect::<Result<Vec<_>, _>>();
        let items = match items {
            Ok(items) => items,
            Err(error) => return render_error_response("provider accounts", error),
        };
        if query
            .open
            .as_deref()
            .is_some_and(|id| !items.iter().any(|item| item.id == id))
        {
            return (StatusCode::NOT_FOUND, "Provider account was not found.").into_response();
        }
        fragment_response(
            StatusCode::OK,
            templates::render_accounts_page(&items, &providers, query.open.as_deref()),
            "provider accounts",
        )
    })();
    tracing::debug!(
        target: "dfcompanion::account_timing",
        elapsed_ms = started.elapsed().as_secs_f64() * 1000.0,
        status = response.status().as_u16(),
        "accounts page complete"
    );
    response
}

async fn navigation_models(State(app): State<Arc<CompanionApp>>) -> Response {
    navigation_models_response(&app, StatusCode::OK, "", false)
}

fn navigation_models_response(
    app: &CompanionApp,
    status: StatusCode,
    error: &str,
    update_selector: bool,
) -> Response {
    let (items, active_id) = match configuration_items(&app.ai.configurations) {
        Ok(items) => items,
        Err(error) => return render_error_response("configuration items", error),
    };
    let rendered = templates::render_navigation_models(&items, active_id.as_deref(), error)
        .and_then(|menu| {
            if update_selector {
                let selector = templates::render_active_configuration(
                    &items,
                    active_id.as_deref(),
                    false,
                    "",
                )?;
                Ok(format!(
                    "{}{menu}",
                    as_partial(&selector, "#active-configuration", "outerHTML"),
                ))
            } else {
                Ok(menu)
            }
        });
    fragment_response(status, rendered, "model navigation")
}

async fn select_navigation_model(
    State(app): State<Arc<CompanionApp>>,
    headers: HeaderMap,
    Form(form): Form<SelectConfigurationForm>,
) -> Response {
    if let Err(status) = validate_local_origin(&headers) {
        return navigation_models_response(&app, status, "Request origin not allowed.", false);
    }
    let id = (!form.id.is_empty()).then_some(form.id.as_str());
    if let Err(error) = app.ai.configurations.set_active(id) {
        return navigation_models_response(&app, StatusCode::BAD_REQUEST, &error, false);
    }
    if id.is_some() {
        let _ = app.orient();
    }
    navigation_models_response(&app, StatusCode::OK, "", true)
}

async fn navigation_accounts(State(app): State<Arc<CompanionApp>>) -> Response {
    match app.ai.configurations.list_accounts() {
        Ok(accounts) => fragment_response(
            StatusCode::OK,
            templates::render_navigation_accounts(&accounts),
            "account navigation",
        ),
        Err(error) => (StatusCode::SERVICE_UNAVAILABLE, error).into_response(),
    }
}

async fn navigation_personas(State(app): State<Arc<CompanionApp>>) -> Response {
    navigation_personas_response(&app, StatusCode::OK, "", false)
}

fn navigation_personas_response(
    app: &CompanionApp,
    status: StatusCode,
    error: &str,
    update_selectors: bool,
) -> Response {
    let (personas, global_id) = match app.ai.configurations.list_personas() {
        Ok(personas) => personas,
        Err(error) => return (StatusCode::SERVICE_UNAVAILABLE, error).into_response(),
    };
    let global_id = global_id.as_deref().unwrap_or("builtin-default");
    let rendered =
        templates::render_navigation_personas(&personas, global_id, error).and_then(|menu| {
            if update_selectors {
                let selector = templates::render_persona_selector(
                    &personas,
                    Some(global_id),
                    &app.lifecycle(),
                    "",
                )?;
                let options = templates::render_global_persona_options(&personas, global_id)?;
                Ok(format!(
                    "{}{}{menu}",
                    as_partial(&selector, "#persona-selector", "innerHTML"),
                    as_partial(&options, "#global-persona", "innerHTML"),
                ))
            } else {
                Ok(menu)
            }
        });
    fragment_response(status, rendered, "Persona navigation")
}

async fn select_navigation_persona(
    State(app): State<Arc<CompanionApp>>,
    headers: HeaderMap,
    Form(form): Form<PersonaSelectionForm>,
) -> Response {
    if let Err(status) = validate_local_origin(&headers) {
        return navigation_personas_response(&app, status, "Request origin not allowed.", false);
    }
    if let Err(error) = app.ai.configurations.set_active_persona(Some(&form.id)) {
        return navigation_personas_response(&app, StatusCode::BAD_REQUEST, &error, false);
    }
    navigation_personas_response(&app, StatusCode::OK, "", true)
}

async fn knowledge_page(State(app): State<Arc<CompanionApp>>) -> Response {
    let articles = match app.ai.knowledge.articles() {
        Ok(articles) => articles,
        Err(error) => return (StatusCode::SERVICE_UNAVAILABLE, error).into_response(),
    };
    fragment_response(
        StatusCode::OK,
        templates::render_knowledge_page(&articles, app.ai.knowledge.live_loading_enabled()),
        "knowledge page",
    )
}

fn personas_page_response(app: &CompanionApp, status: StatusCode, error: &str) -> Response {
    personas_page_response_with_open_persona(app, status, error, None)
}

fn personas_page_response_with_open_persona(
    app: &CompanionApp,
    status: StatusCode,
    error: &str,
    open_persona_id: Option<&str>,
) -> Response {
    let (personas, global_id) = match app.ai.configurations.list_personas() {
        Ok(personas) => personas,
        Err(error) => return (StatusCode::SERVICE_UNAVAILABLE, error).into_response(),
    };
    let lifecycle = app.lifecycle();
    fragment_response(
        status,
        templates::render_personas_page(
            &personas,
            global_id.as_deref().unwrap_or("builtin-default"),
            (lifecycle.state == crate::game_state::LifecycleState::MapLoaded)
                .then_some(lifecycle.fortress_persona_id.as_deref())
                .flatten(),
            lifecycle.state == crate::game_state::LifecycleState::MapLoaded,
            lifecycle.fortress_name.as_deref(),
            open_persona_id,
            error,
        ),
        "Personas page",
    )
}

async fn personas_page(State(app): State<Arc<CompanionApp>>) -> Response {
    personas_page_response(&app, StatusCode::OK, "")
}

async fn create_persona(
    State(app): State<Arc<CompanionApp>>,
    headers: HeaderMap,
    Form(form): Form<PersonaForm>,
) -> Response {
    if let Err(status) = validate_local_origin(&headers) {
        return personas_page_response(&app, status, "Request origin not allowed.");
    }
    if let Err(error) = app
        .ai
        .configurations
        .create_persona(&form.name, &form.persona_text)
    {
        return personas_page_response(&app, StatusCode::BAD_REQUEST, &error);
    }
    personas_page_response(&app, StatusCode::OK, "")
}

async fn update_persona(
    State(app): State<Arc<CompanionApp>>,
    Path(id): Path<String>,
    headers: HeaderMap,
    Form(form): Form<PersonaForm>,
) -> Response {
    if let Err(status) = validate_local_origin(&headers) {
        return personas_page_response_with_open_persona(
            &app,
            status,
            "Request origin not allowed.",
            Some(&id),
        );
    }
    if let Err(error) = app
        .ai
        .configurations
        .update_persona(&id, &form.name, &form.persona_text)
    {
        return personas_page_response_with_open_persona(
            &app,
            StatusCode::BAD_REQUEST,
            &error,
            Some(&id),
        );
    }
    personas_page_response_with_open_persona(&app, StatusCode::OK, "", Some(&id))
}

async fn delete_persona(
    State(app): State<Arc<CompanionApp>>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    if let Err(status) = validate_local_origin(&headers) {
        return personas_page_response(&app, status, "Request origin not allowed.");
    }
    if let Err(error) = app.ai.configurations.delete_persona(&id) {
        return personas_page_response(&app, StatusCode::BAD_REQUEST, &error);
    }
    personas_page_response(&app, StatusCode::OK, "")
}

async fn select_global_persona(
    State(app): State<Arc<CompanionApp>>,
    headers: HeaderMap,
    Form(form): Form<PersonaSelectionForm>,
) -> Response {
    if let Err(status) = validate_local_origin(&headers) {
        return personas_page_response(&app, status, "Request origin not allowed.");
    }
    if let Err(error) = app.ai.configurations.set_active_persona(Some(&form.id)) {
        return personas_page_response(&app, StatusCode::BAD_REQUEST, &error);
    }
    personas_page_response(&app, StatusCode::OK, "")
}

async fn select_fortress_persona(
    State(app): State<Arc<CompanionApp>>,
    headers: HeaderMap,
    Form(form): Form<PersonaSelectionForm>,
) -> Response {
    if let Err(status) = validate_local_origin(&headers) {
        return personas_page_response(&app, status, "Request origin not allowed.");
    }
    match apply_fortress_persona(&app, &form.id).await {
        Ok(()) => personas_page_response(&app, StatusCode::OK, ""),
        Err((status, error)) => personas_page_response(&app, status, &error),
    }
}

async fn apply_fortress_persona(app: &CompanionApp, id: &str) -> Result<(), (StatusCode, String)> {
    let persona_id = (!id.is_empty()).then_some(id);
    if let Some(persona_id) = persona_id {
        let (personas, _) = app
            .ai
            .configurations
            .list_personas()
            .map_err(|error| (StatusCode::SERVICE_UNAVAILABLE, error))?;
        if !personas.iter().any(|persona| persona.id == persona_id) {
            return Err((
                StatusCode::BAD_REQUEST,
                "Choose an existing Persona.".to_owned(),
            ));
        }
    }
    app.set_fortress_persona(persona_id)
        .await
        .map_err(|error| (StatusCode::BAD_REQUEST, error))
}

async fn navigation_fortress_personas(State(app): State<Arc<CompanionApp>>) -> Response {
    fortress_persona_menu_response(&app, StatusCode::OK, "", false)
}

fn fortress_persona_menu_response(
    app: &CompanionApp,
    status: StatusCode,
    error: &str,
    update_selector: bool,
) -> Response {
    let lifecycle = app.lifecycle();
    if lifecycle.state != crate::game_state::LifecycleState::MapLoaded {
        return (
            StatusCode::CONFLICT,
            "<p role=\"alert\">Load a fortress to select its Persona.</p>",
        )
            .into_response();
    }
    match app.ai.configurations.list_personas() {
        Ok((personas, global_id)) => {
            let rendered = templates::render_navigation_fortress_personas(
                &personas,
                global_id.as_deref(),
                &lifecycle,
                error,
            )
            .and_then(|menu| {
                if update_selector {
                    let selector = templates::render_persona_selector(
                        &personas,
                        global_id.as_deref(),
                        &lifecycle,
                        "",
                    )?;
                    Ok(format!(
                        "{}{menu}",
                        as_partial(&selector, "#persona-selector", "innerHTML")
                    ))
                } else {
                    Ok(menu)
                }
            });
            fragment_response(status, rendered, "fortress Persona menu")
        }
        Err(error) => render_error_response("Persona selector", RenderError::new(&error)),
    }
}

async fn select_fortress_persona_fragment(
    State(app): State<Arc<CompanionApp>>,
    headers: HeaderMap,
    Form(form): Form<PersonaSelectionForm>,
) -> Response {
    if let Err(status) = validate_local_origin(&headers) {
        return fortress_persona_menu_response(&app, status, "Request origin not allowed.", false);
    }
    match apply_fortress_persona(&app, &form.id).await {
        Ok(()) => fortress_persona_menu_response(&app, StatusCode::OK, "", true),
        Err((status, error)) => fortress_persona_menu_response(&app, status, &error, false),
    }
}

#[allow(clippy::result_large_err)]
fn account_item(app: &CompanionApp, id: &str) -> Result<templates::AccountListItem, Response> {
    let accounts = app
        .ai
        .configurations
        .list_accounts()
        .map_err(|error| (StatusCode::SERVICE_UNAVAILABLE, error).into_response())?;
    let account = accounts
        .into_iter()
        .find(|account| account.id == id)
        .ok_or_else(|| {
            (StatusCode::NOT_FOUND, "Provider account was not found.").into_response()
        })?;
    templates::AccountListItem::from_account(account)
        .map_err(|error| render_error_response("provider account", error))
}

fn account_error_response(status: StatusCode, id: &str, error: &str) -> Response {
    fragment_response(
        status,
        templates::render_account_error(id, error),
        "provider account error",
    )
}

fn account_section_error(status: StatusCode, id: &str, section: &str, error: &str) -> Response {
    account_error_response(status, &format!("{id}-{section}"), error)
}

fn account_section_response(
    app: &CompanionApp,
    id: &str,
    section: &str,
    message: &str,
) -> Response {
    match account_item(app, id) {
        Ok(item) => fragment_response(
            StatusCode::OK,
            templates::render_account_updated(&item, section, message),
            "provider account section",
        ),
        Err(response) => response,
    }
}

fn account_summary_response(app: &CompanionApp, id: &str) -> Response {
    match account_item(app, id) {
        Ok(item) => fragment_response(
            StatusCode::OK,
            templates::render_account_summary(&item),
            "provider account",
        ),
        Err(response) => response,
    }
}

async fn edit_account_fragment(
    State(app): State<Arc<CompanionApp>>,
    Path(id): Path<String>,
) -> Response {
    match account_item(&app, &id) {
        Ok(item) => fragment_response(
            StatusCode::OK,
            templates::render_account_editor(&item),
            "provider account editor",
        ),
        Err(response) => response,
    }
}

async fn closed_account_fragment(
    State(app): State<Arc<CompanionApp>>,
    Path(id): Path<String>,
) -> Response {
    account_summary_response(&app, &id)
}

async fn reload_account_discovery_fragment(
    State(app): State<Arc<CompanionApp>>,
    Path(id): Path<String>,
) -> Response {
    account_section_response(&app, &id, "discovery", "Discovery settings reloaded.")
}

async fn create_account_fragment(
    State(app): State<Arc<CompanionApp>>,
    headers: HeaderMap,
    Form(form): Form<AccountForm>,
) -> Response {
    if let Err(status) = validate_local_origin(&headers) {
        return account_error_response(status, "new", "Request origin not allowed.");
    }
    let Some(method) = supported_interaction_method_from_name(&form.interaction_method) else {
        return account_error_response(
            StatusCode::BAD_REQUEST,
            "new",
            "Invalid interaction method.",
        );
    };
    let providers = match built_in_providers() {
        Ok(providers) => providers,
        Err(error) => {
            return account_error_response(StatusCode::INTERNAL_SERVER_ERROR, "new", &error)
        }
    };
    let id = match app
        .ai
        .configurations
        .create_account(&form.name, method, &form.url)
    {
        Ok(id) => id,
        Err(error) => return account_error_response(StatusCode::BAD_REQUEST, "new", &error),
    };
    match account_item(&app, &id) {
        Ok(item) => fragment_response(
            StatusCode::OK,
            templates::render_created_account(&item, &providers),
            "created provider account",
        ),
        Err(response) => response,
    }
}

async fn update_account_fragment(
    State(app): State<Arc<CompanionApp>>,
    Path(id): Path<String>,
    headers: HeaderMap,
    Form(form): Form<AccountForm>,
) -> Response {
    if let Err(status) = validate_local_origin(&headers) {
        return account_section_error(status, &id, "connection", "Request origin not allowed.");
    }
    let Some(method) = supported_interaction_method_from_name(&form.interaction_method) else {
        return account_section_error(
            StatusCode::BAD_REQUEST,
            &id,
            "connection",
            "Invalid interaction method.",
        );
    };
    let original = match (
        form.original_method.as_deref(),
        form.original_url.as_deref(),
    ) {
        (Some(method), Some(url)) => {
            supported_interaction_method_from_name(method).map(|method| (method, url))
        }
        _ => None,
    };
    let Some(original) = original else {
        return account_section_error(
            StatusCode::BAD_REQUEST,
            &id,
            "connection",
            "Reload the account form before saving.",
        );
    };
    if let Err(error) = app.ai.configurations.update_account(
        &id,
        &form.name,
        method,
        &form.url,
        form.confirm_connection_change.is_some(),
        Some(original),
    ) {
        return account_section_error(StatusCode::BAD_REQUEST, &id, "connection", &error);
    }
    account_section_response(&app, &id, "connection", "Connection saved.")
}

async fn update_account_settings_fragment(
    State(app): State<Arc<CompanionApp>>,
    Path(id): Path<String>,
    headers: HeaderMap,
    Form(form): Form<AccountSettingsForm>,
) -> Response {
    let error =
        |message: &str| account_section_error(StatusCode::BAD_REQUEST, &id, "settings", message);
    if let Err(status) = validate_local_origin(&headers) {
        return account_section_error(status, &id, "settings", "Request origin not allowed.");
    }
    let Some(method) = supported_interaction_method_from_name(&form.interaction_method) else {
        return error("Invalid interaction method.");
    };
    let Some(original_method) = supported_interaction_method_from_name(&form.original_method)
    else {
        return error("Reload the account form before saving.");
    };
    let protocol = match form.discovery_protocol.as_str() {
        "" => None,
        "OpenAI" => Some(genai::adapter::AdapterKind::OpenAI),
        "Anthropic" => Some(genai::adapter::AdapterKind::Anthropic),
        _ => return error("Choose a valid model-list protocol."),
    };
    if let Err(message) = app.ai.configurations.update_account_settings(
        &id,
        AccountSettingsInput {
            name: &form.name,
            interaction_method: method,
            url: &form.url,
            expected_connection: (original_method, &form.original_url),
            confirm_connection_change: form.confirm_connection_change.is_some(),
            discovery_url: &form.discovery_url,
            discovery_protocol: protocol,
            confirm_external: form.confirm_external.is_some(),
            confirm_shared: form.confirm_shared.is_some(),
        },
    ) {
        return error(&message);
    }
    match account_item(&app, &id) {
        Ok(item) => fragment_response(
            StatusCode::OK,
            templates::render_account_settings_updated(&item),
            "provider account settings",
        ),
        Err(response) => response,
    }
}

async fn delete_account_fragment(
    State(app): State<Arc<CompanionApp>>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    if let Err(status) = validate_local_origin(&headers) {
        return account_section_error(status, &id, "delete", "Request origin not allowed.");
    }
    if let Err(error) = app.ai.configurations.delete_account(&id) {
        return account_section_error(StatusCode::BAD_REQUEST, &id, "delete", &error);
    }
    fragment_response(
        StatusCode::OK,
        Ok(as_partial("", &format!("#account-{id}"), "delete")),
        "deleted provider account",
    )
}

async fn save_account_key_fragment(
    State(app): State<Arc<CompanionApp>>,
    Path(id): Path<String>,
    headers: HeaderMap,
    Form(form): Form<ApiKeyForm>,
) -> Response {
    if let Err(status) = validate_local_origin(&headers) {
        return account_section_error(status, &id, "key", "Request origin not allowed.");
    }
    if let Err(error) = app
        .ai
        .configurations
        .save_account_api_key(&id, &form.api_key)
    {
        return account_section_error(StatusCode::BAD_REQUEST, &id, "key", &error);
    }
    account_section_response(&app, &id, "key", "API key saved.")
}

async fn forget_account_key_fragment(
    State(app): State<Arc<CompanionApp>>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    if let Err(status) = validate_local_origin(&headers) {
        return account_section_error(status, &id, "forget-key", "Request origin not allowed.");
    }
    if let Err(error) = app.ai.configurations.forget_account_api_key(&id) {
        return account_section_error(StatusCode::SERVICE_UNAVAILABLE, &id, "forget-key", &error);
    }
    account_section_response(&app, &id, "key", "API key forgotten.")
}

async fn create_account_model_fragment(
    State(app): State<Arc<CompanionApp>>,
    Path(id): Path<String>,
    headers: HeaderMap,
    Form(form): Form<AccountModelForm>,
) -> Response {
    if let Err(status) = validate_local_origin(&headers) {
        return account_section_error(status, &id, "model", "Request origin not allowed.");
    }
    if let Err(error) =
        app.ai
            .configurations
            .create_model_for_account(&id, &form.name, &form.model_id)
    {
        return account_section_error(StatusCode::BAD_REQUEST, &id, "model", &error);
    }
    account_section_response(&app, &id, "model", "Model profile added.")
}

async fn save_account_discovery_fragment(
    State(app): State<Arc<CompanionApp>>,
    Path(id): Path<String>,
    headers: HeaderMap,
    Form(form): Form<DiscoverySettingsForm>,
) -> Response {
    if let Err(status) = validate_local_origin(&headers) {
        return account_section_error(status, &id, "discovery", "Request origin not allowed.");
    }
    let Some(method) = supported_interaction_method_from_name(&form.original_method) else {
        return account_section_error(
            StatusCode::BAD_REQUEST,
            &id,
            "discovery",
            "Reload the account form before saving.",
        );
    };
    let protocol = match form.protocol.as_str() {
        "" => None,
        "OpenAI" => Some(genai::adapter::AdapterKind::OpenAI),
        "Anthropic" => Some(genai::adapter::AdapterKind::Anthropic),
        _ => {
            return account_section_error(
                StatusCode::BAD_REQUEST,
                &id,
                "discovery",
                "Choose a valid model-list protocol.",
            )
        }
    };
    if let Err(error) = app.ai.configurations.set_account_discovery_override(
        &id,
        &form.url,
        protocol,
        form.confirm_external.is_some(),
        form.confirm_shared.is_some(),
        Some((method, &form.original_url)),
    ) {
        return account_section_error(StatusCode::BAD_REQUEST, &id, "discovery", &error);
    }
    account_section_response(&app, &id, "discovery", "Model discovery settings saved.")
}

fn fragment_response(
    status: StatusCode,
    rendered: Result<String, RenderError>,
    what: &str,
) -> Response {
    match rendered {
        Ok(html) => (status, [(header::CACHE_CONTROL, "no-store")], Html(html)).into_response(),
        Err(error) => {
            eprintln!("Could not render {what}: {error}");
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                format!("Could not render {what}."),
            )
                .into_response()
        }
    }
}

/// Handles GET requests for the AI configuration list fragment
async fn configuration_list_fragment(State(app): State<Arc<CompanionApp>>) -> Response {
    let (items, _active_id) = match configuration_items(&app.ai.configurations) {
        Ok(items) => items,
        Err(err) => return render_error_response("AI configurations", err),
    };

    let rendered =
        templates::render_configuration_list(&items).and_then(|list| with_selector(&app, list));
    fragment_response(StatusCode::OK, rendered, "AI configurations")
}

/// Handles GET requests for the new AI configuration form fragment
async fn new_configuration_form_fragment(State(app): State<Arc<CompanionApp>>) -> Response {
    let accounts = match app.ai.configurations.list_accounts() {
        Ok(accounts) => accounts,
        Err(error) => return (StatusCode::SERVICE_UNAVAILABLE, error).into_response(),
    };
    let accounts = accounts
        .into_iter()
        .map(templates::AccountListItem::from_account)
        .collect::<Result<Vec<_>, _>>();
    fragment_response(
        StatusCode::OK,
        accounts.and_then(|accounts| templates::render_empty_create_form(&accounts, "")),
        "new configuration form",
    )
}

/// Handles GET requests for the edit AI configuration form fragment
async fn edit_configuration_form_fragment(
    State(app): State<Arc<CompanionApp>>,
    Path(id): Path<String>,
) -> Response {
    let config = match app.ai.configurations.try_get(&id) {
        Ok(Some(config)) => config,
        Ok(None) => {
            return (StatusCode::NOT_FOUND, "AI configuration was not found.").into_response()
        }
        Err(response) => return (StatusCode::INTERNAL_SERVER_ERROR, response).into_response(),
    };
    let account_name = match app.ai.configurations.account_name_for_profile(&id) {
        Ok(name) => name,
        Err(error) => return (StatusCode::INTERNAL_SERVER_ERROR, error).into_response(),
    };
    fragment_response(
        StatusCode::OK,
        templates::render_edit_form(&config, &account_name, ""),
        "edit configuration form",
    )
}

/// Handles GET requests for the closed AI configuration form fragment
async fn closed_new_configuration_form_fragment(State(_app): State<Arc<CompanionApp>>) -> Response {
    fragment_response(
        StatusCode::OK,
        templates::render_create_closed(),
        "closed configuration form",
    )
}

///
/// POST handler for creating a new AI configuration
///
async fn create_configuration_fragment(
    State(app): State<Arc<CompanionApp>>,
    headers: HeaderMap,
    Form(form): Form<ModelSettingsForm>,
) -> Response {
    if let Err(status) = validate_local_origin(&headers) {
        return (status, "Request origin not allowed.").into_response();
    }
    let Some(account_id) = form.account_id.as_deref().filter(|id| !id.is_empty()) else {
        return configuration_form_error_response(
            StatusCode::BAD_REQUEST,
            "new",
            "Choose a provider account.",
        );
    };
    let reasoning_mode = match ReasoningMode::from_name(&form.reasoning_mode) {
        Some(mode) => mode,
        None => {
            return configuration_form_error_response(
                StatusCode::BAD_REQUEST,
                "new",
                "Invalid reasoning mode",
            );
        }
    };
    let configuration = match app
        .ai
        .configurations
        .create_model_for_account_with_settings(
            account_id,
            ModelSettingsInput {
                name: &form.name,
                model_id: &form.model_id,
                token_budget: TokenBudget {
                    context_window_tokens: form.context_window_tokens,
                    max_output_tokens: form.max_output_tokens,
                },
                reasoning_mode,
            },
        ) {
        Ok(configuration) => configuration,
        Err(error) => {
            return configuration_form_error_response(StatusCode::BAD_REQUEST, "new", &error)
        }
    };
    let item = match configuration_item(&app, &configuration) {
        Ok(item) => item,
        Err(response) => return response,
    };
    let rendered = templates::render_created_configuration(&item)
        .and_then(|created| with_selector(&app, created));
    fragment_response(StatusCode::OK, rendered, "created configuration")
}

async fn create_shared_model_fragment(
    State(app): State<Arc<CompanionApp>>,
    Path(id): Path<String>,
    headers: HeaderMap,
    Form(form): Form<SharedAccountForm>,
) -> Response {
    if let Err(status) = validate_local_origin(&headers) {
        return configuration_form_error_response(
            status,
            &format!("{id}-duplicate"),
            "Request origin not allowed.",
        );
    }
    let configuration =
        match app
            .ai
            .configurations
            .create_with_shared_account(&id, &form.name, &form.model_id)
        {
            Ok(configuration) => configuration,
            Err(error) => {
                return configuration_form_error_response(
                    StatusCode::BAD_REQUEST,
                    &format!("{id}-duplicate"),
                    &error,
                );
            }
        };
    let item = match configuration_item(&app, &configuration) {
        Ok(item) => item,
        Err(response) => return response,
    };
    fragment_response(
        StatusCode::OK,
        templates::render_configuration_summary(&item).and_then(|html| with_selector(&app, html)),
        "shared model profile",
    )
}

/// Handles GET requests for the list of built-in AI providers.
async fn list_providers() -> Response {
    match crate::ai_providers::built_in_providers() {
        Ok(providers) => {
            ([(header::CACHE_CONTROL, "no-store")], axum::Json(providers)).into_response()
        }
        Err(error) => {
            eprintln!("{error}");
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                "Could not load built-in AI providers.",
            )
                .into_response()
        }
    }
}

async fn discover_configuration_models(
    State(app): State<Arc<CompanionApp>>,
    Path(id): Path<String>,
    headers: HeaderMap,
    Form(form): Form<ModelDiscoveryForm>,
) -> Response {
    if let Err(status) = validate_local_origin(&headers) {
        return (status, "Request origin not allowed.").into_response();
    }
    let target = if id == "new" {
        form.account_id
            .as_deref()
            .filter(|id| !id.is_empty())
            .ok_or_else(|| "Choose a provider account before discovering models.".to_owned())
            .and_then(|account_id| {
                app.ai
                    .configurations
                    .discovery_target_for_account(account_id)
            })
    } else {
        let method = form
            .interaction_method
            .as_deref()
            .and_then(supported_interaction_method_from_name)
            .ok_or_else(|| {
                "Choose a valid interaction method before discovering models.".to_owned()
            });
        method.and_then(|method| {
            let url = form
                .url
                .as_deref()
                .ok_or_else(|| "The provider URL is missing.".to_owned())?;
            app.ai
                .configurations
                .discovery_target_for_connection(&id, method, url)
                .map(|target| (method, target))
        })
    };
    let (method, target) = match target {
        Ok(target) => target,
        Err(error) => {
            return fragment_response(
                StatusCode::OK,
                templates::render_model_discovery_result(&id, &[], &error),
                "model discovery",
            )
        }
    };
    let result = ai_providers::discover_models(target).await;
    let (models, message) = match result.and_then(|models| {
        ai_providers::merge_model_suggestions(method, models).map(|models| (models, String::new()))
    }) {
        Ok(result) => result,
        Err(error) => (Vec::new(), error),
    };
    fragment_response(
        StatusCode::OK,
        templates::render_model_discovery_result(&id, &models, &message),
        "model discovery",
    )
}

fn configuration_form_error_response(
    status: StatusCode,
    id: &str,
    error_message: &str,
) -> Response {
    fragment_response(
        status,
        render_configuration_form_error(id, error_message),
        error_message,
    )
}

/// Handles PUT requests for updating an AI configuration
async fn update_configuration_fragment(
    State(app): State<Arc<CompanionApp>>,
    Path(id): Path<String>,
    headers: HeaderMap,
    Form(form): Form<ModelSettingsForm>,
) -> Response {
    if let Err(status) = validate_local_origin(&headers) {
        return (status, "Request origin not allowed.").into_response();
    }
    let reasoning_mode = match ReasoningMode::from_name(&form.reasoning_mode) {
        Some(mode) => mode,
        None => {
            return configuration_form_error_response(
                StatusCode::BAD_REQUEST,
                &id,
                "Invalid reasoning mode",
            );
        }
    };
    let configuration = match app.ai.configurations.update_model_settings(
        &id,
        ModelSettingsInput {
            name: &form.name,
            model_id: &form.model_id,
            token_budget: TokenBudget {
                context_window_tokens: form.context_window_tokens,
                max_output_tokens: form.max_output_tokens,
            },
            reasoning_mode,
        },
    ) {
        Ok(configuration) => configuration,
        Err(error) => {
            return configuration_form_error_response(StatusCode::BAD_REQUEST, &id, &error);
        }
    };
    let item = match configuration_item(&app, &configuration) {
        Ok(item) => item,
        Err(response) => return response,
    };
    let rendered = templates::render_configuration_summary(&item)
        .and_then(|created| with_selector(&app, created));
    fragment_response(StatusCode::OK, rendered, "updated configuration")
}

/// Handles GET requests for the active AI configuration fragment.
async fn active_configuration_fragment(State(app): State<Arc<CompanionApp>>) -> Response {
    active_configuration_response(&app, StatusCode::OK, String::new())
}

/// Handles POST requests to select an AI configuration.
async fn select_configuration_fragment(
    State(app): State<Arc<CompanionApp>>,
    headers: HeaderMap,
    Form(form): Form<SelectConfigurationForm>,
) -> Response {
    if let Err(status) = validate_local_origin(&headers) {
        return (status, "Request origin not allowed.").into_response();
    }

    let id = Some(form.id.as_str()).filter(|id| !id.is_empty());
    if let Err(error) = app.ai.configurations.set_active(id) {
        return active_configuration_response(&app, StatusCode::BAD_REQUEST, error);
    }
    if id.is_some() {
        let _ = app.orient();
    }

    active_configuration_response(&app, StatusCode::OK, String::new())
}

fn active_configuration_response(
    app: &CompanionApp,
    status: StatusCode,
    error: String,
) -> Response {
    let (items, active_id) = match configuration_items(&app.ai.configurations) {
        Ok(items) => items,
        Err(error) => return render_error_response("configuration items", error),
    };
    fragment_response(
        status,
        templates::render_active_configuration(&items, active_id.as_deref(), false, &error),
        "active AI configuration",
    )
}

/// Looks up a configuration and builds its list item, or the error response.
#[allow(clippy::result_large_err)]
fn configuration_item(
    app: &CompanionApp,
    configuration: &AiConfiguration,
) -> Result<ConfigurationListItem, Response> {
    let has_api_key = app
        .ai
        .configurations
        .has_api_key(&configuration.id)
        .map_err(|error| (StatusCode::SERVICE_UNAVAILABLE, error).into_response())?;
    let account_name = app
        .ai
        .configurations
        .account_name_for_profile(&configuration.id)
        .map_err(|error| (StatusCode::INTERNAL_SERVER_ERROR, error).into_response())?;
    Ok(ConfigurationListItem::from_configuration(
        configuration,
        account_name,
        has_api_key,
    ))
}

#[allow(clippy::result_large_err)]
fn existing_configuration_item(
    app: &CompanionApp,
    id: &str,
) -> Result<ConfigurationListItem, Response> {
    let configuration = app
        .ai
        .configurations
        .try_get(id)
        .map_err(|error| (StatusCode::INTERNAL_SERVER_ERROR, error).into_response())?;
    let configuration = match configuration {
        Some(config) => config,
        None => {
            return Err((StatusCode::NOT_FOUND, "AI configuration was not found.").into_response())
        }
    };
    configuration_item(app, &configuration)
}

fn as_partial(html: &str, target: &str, swap: &str) -> String {
    format!("\n<hx-partial hx-target=\"{target}\" hx-swap=\"{swap}\">{html}</hx-partial>\n")
}

fn get_active_configuration_selector(app: &CompanionApp) -> Result<String, RenderError> {
    let (items, active_id) = configuration_items(&app.ai.configurations)?;
    templates::render_active_configuration(&items, active_id.as_deref(), true, "")
}

/// Adds the active-configuration selector to the given HTML as an out-of-band
/// swap. Use this when something about the selection list in the may have
/// changed.
///
/// Argument `html` is the replacement for the triggering element. Even if
/// empty, it's assumed that the intent is to replace it. If you want to send
/// the selector only, leaving the triggering element unchanged, use the result
/// of get_active_configuration_selector directly. Note that this behavior can
/// be affected by htmx global settings and the hx-swap swapEmpty modifier.
fn with_selector(app: &CompanionApp, html: String) -> Result<String, RenderError> {
    // Note that there was a bug in htmx 4 where deleting the triggering element
    // would cause following partials to not find their targets. So we prepend,
    // rather than append, the selector to the HTML.
    //
    // Note that hx-target="this" does not seem to work as expected.
    let selector = get_active_configuration_selector(app)?;
    if html.is_empty() {
        Ok(selector + &as_partial("", "closest tr", "delete"))
    } else {
        Ok(selector + &html)
    }
}

/// Handles GET requests for the closed AI configuration summary fragment.
async fn closed_configuration_summary_fragment(
    State(app): State<Arc<CompanionApp>>,
    Path(id): Path<String>,
) -> Response {
    match existing_configuration_item(&app, &id) {
        Ok(item) => fragment_response(
            StatusCode::OK,
            templates::render_configuration_summary(&item),
            "AI configuration",
        ),
        Err(response) => response,
    }
}

/// Handles DELETE requests to remove an AI configuration.
async fn delete_configuration(
    State(app): State<Arc<CompanionApp>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    if let Err(status) = validate_local_origin(&headers) {
        return configuration_form_error_response(status, &id, "Request origin not allowed.");
    }

    // The delete request comes only from the AI configuration edit form. On
    // success, we return a response that omits the now-gone summary line, and
    // includes an out-of-band fragment to update the active configuration list
    // control. On failure, we return an out-of-band form error and don't swap
    // the form out.

    match app.ai.configurations.try_get(&id) {
        Err(error) => return configuration_form_error_response(StatusCode::NOT_FOUND, &id, &error),
        Ok(None) => (), // Already gone. Odd, but no harm done. Desired state already achieved.
        Ok(Some(_)) => {
            if let Err(error) = app.ai.configurations.delete(&id) {
                return configuration_form_error_response(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    &id,
                    &error,
                );
            }
        }
    }
    // Note that since we're sending an out-of-band response, and we want the
    // current triggering element to go away, we have to send something trivial
    // to replace it.
    let rendered = with_selector(&app, "".to_string());
    fragment_response(StatusCode::OK, rendered, "deleted configuration")
}

/// Handles GET requests for configuration page JavaScript.
async fn configuration_script() -> impl IntoResponse {
    (
        [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")],
        include_str!("web/static/ai-configurations.js"),
    )
}

/// Handles GET requests for the main app JavaScript.
async fn app_script() -> impl IntoResponse {
    (
        [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")],
        include_str!("web/static/app.js"),
    )
}

async fn navigation_script() -> impl IntoResponse {
    (
        [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")],
        include_str!("web/static/navigation.js"),
    )
}

/// Handles GET requests for the htmx JavaScript library.
async fn htmx_script() -> impl IntoResponse {
    (
        [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")],
        include_str!("web/static/vendor/htmx.min.js"),
    )
}

/// Handles GET requests for the htmx SSE JavaScript library.
async fn htmx_sse_script() -> impl IntoResponse {
    (
        [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")],
        include_str!("web/static/vendor/hx-sse.min.js"),
    )
}

/// Handles GET requests for the main stylesheet.
async fn stylesheet() -> impl IntoResponse {
    (
        [(header::CONTENT_TYPE, "text/css; charset=utf-8")],
        include_str!("web/static/style.css"),
    )
}

/// Turns a recorded notification into the HTML list item the page appends.
/// `live` is false while replaying history, so replays never beep. The SSE
/// event id is `epoch:id`, so a reconnecting browser's `Last-Event-ID` always
/// names both the entry and the log generation it came from.
/// Whether a notification should offer a rollback button: only user inputs at
/// or after the rollback floor are still eligible.
fn rollback_eligible(message: &DisplayMessage, id: u64, floor: Option<NotificationId>) -> bool {
    message.kind == DisplayMessageKind::User
        && message.input_state.is_some()
        && floor.is_some_and(|floor| id >= floor.0)
}

fn notification_events(
    epoch: u64,
    id: u64,
    message: &DisplayMessage,
    live: bool,
    rollback_eligible: bool,
) -> Vec<Event> {
    let html = match templates::render_notification(id, message, rollback_eligible) {
        Ok(html) => html,
        Err(error) => {
            eprintln!("Could not render notification: {error}");
            return Vec::new();
        }
    };
    // Unnamed events are swapped into the page; named ones become DOM events.
    let mut events = vec![Event::default().id(format!("{epoch}:{id}")).data(html)];
    if message.beep && live {
        events.push(Event::default().event("beep").data(""));
    }
    events
}

/// The out-of-band swap that updates an already-rendered notification's
/// state badge in place.
fn state_change_events(id: u64, state: InputState) -> Vec<Event> {
    match templates::render_notification_state(id, state) {
        Ok(html) => vec![Event::default().data(html)],
        Err(error) => {
            eprintln!("Could not render notification state: {error}");
            Vec::new()
        }
    }
}

/// Parses a `Last-Event-ID` header value of the form `epoch:id`.
fn parse_cursor(value: &str) -> Option<(u64, u64)> {
    let (epoch, id) = value.split_once(':')?;
    Some((epoch.parse().ok()?, id.parse().ok()?))
}

/// Checkboxes are only submitted when checked, so presence means enabled.
#[derive(Deserialize)]
struct AutomaticTurnsForm {
    event_turns: Option<String>,
}

/// Handles POST requests to configure automatic turns.
async fn set_automatic_turns(
    State(app): State<Arc<CompanionApp>>,
    headers: HeaderMap,
    Form(form): Form<AutomaticTurnsForm>,
) -> Response {
    if let Err(status) = validate_local_origin(&headers) {
        return (status, "Request origin not allowed.").into_response();
    }
    app.set_event_turns(form.event_turns.is_some());
    StatusCode::NO_CONTENT.into_response()
}

#[derive(Deserialize)]
struct CheckinForm {
    session_id: String,
    periodic_turns: Option<String>,
}

async fn set_checkin(
    State(app): State<Arc<CompanionApp>>,
    headers: HeaderMap,
    Form(form): Form<CheckinForm>,
) -> Response {
    if let Err(status) = validate_local_origin(&headers) {
        return (status, "Request origin not allowed.").into_response();
    }
    let interval = form.periodic_turns.is_some().then_some(1200);
    match app.set_checkin_interval(&form.session_id, interval).await {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(error) => {
            app.refresh_checkin_settings();
            app.notifier().notify(DisplayMessage::new(
                DisplayMessageKind::Warning,
                format!("Could not update check-ins: {error}"),
            ));
            (StatusCode::CONFLICT, error).into_response()
        }
    }
}

fn checkin_state_stream(
    app: Arc<CompanionApp>,
) -> impl tokio_stream::Stream<Item = Result<Event, Infallible>> {
    futures_util::stream::unfold(
        (app.subscribe_checkin_settings(), true),
        |(mut receiver, initial)| async move {
            if !initial && receiver.changed().await.is_err() {
                return None;
            }
            let settings = receiver.borrow_and_update().clone();
            let html = match templates::render_checkin_control(settings.as_ref()) {
                Ok(html) => html,
                Err(error) => {
                    tracing::error!(%error, "Could not render check-in settings");
                    "Check-in settings are unavailable. Refresh the page.".to_owned()
                }
            };
            let html =
                format!("<div id=\"checkin-control\" hx-swap-oob=\"innerHTML\">{html}</div>");
            Some((Ok(Event::default().data(html)), (receiver, false)))
        },
    )
}

async fn ui_events(
    State(app): State<Arc<CompanionApp>>,
    headers: HeaderMap,
) -> Sse<impl tokio_stream::Stream<Item = Result<Event, Infallible>>> {
    let streams: Vec<BoxStream<'static, Result<Event, Infallible>>> = vec![
        notification_stream(app.clone(), headers).boxed(),
        chat_state_stream(app.clone()).boxed(),
        lifecycle_state_stream(app.clone()).boxed(),
        checkin_state_stream(app.clone()).boxed(),
        rollback_floor_stream(app).boxed(),
    ];
    Sse::new(futures_util::stream::select_all(streams)).keep_alive(KeepAlive::default())
}

fn notification_stream(
    app: Arc<CompanionApp>,
    headers: HeaderMap,
) -> impl tokio_stream::Stream<Item = Result<Event, Infallible>> {
    // A reconnecting browser says where it left off, as `epoch:id`, so it
    // isn't sent messages it already has.
    let cursor = headers
        .get("last-event-id")
        .and_then(|value| value.to_str().ok())
        .and_then(parse_cursor);
    let subscription = app.history.subscribe_from(cursor);
    let epoch = subscription.epoch;

    let floor = app.rollback_floor();
    let mut backlog_events: Vec<Result<Event, Infallible>> = Vec::new();
    if subscription.reset {
        // The browser's remembered ids no longer exist: tell it to drop
        // everything before replaying the current, complete backlog.
        backlog_events.push(Ok(Event::default().event("reset").data("")));
    }
    backlog_events.extend(
        subscription
            .backlog
            .into_iter()
            .flat_map(|(id, message)| {
                let eligible = rollback_eligible(&message, id, floor);
                notification_events(epoch, id, &message, false, eligible)
            })
            .map(Ok),
    );
    let backlog = tokio_stream::iter(backlog_events);

    let live = futures_util::stream::unfold(
        (subscription.receiver, epoch, app.clone()),
        |(mut receiver, epoch, app)| async move {
            let notification = receiver.recv().await;
            let (events, epoch) = match notification {
                Ok(HistoryEvent::Added(id, message)) => {
                    let eligible = rollback_eligible(&message, id, app.rollback_floor());
                    (
                        notification_events(epoch, id, &message, true, eligible),
                        epoch,
                    )
                }
                Ok(HistoryEvent::StateChanged(id, state)) => {
                    (state_change_events(id, state), epoch)
                }
                Ok(HistoryEvent::Reset(_)) | Err(RecvError::Lagged(_)) => {
                    if let Err(RecvError::Lagged(count)) = notification {
                        tracing::warn!(
                            count,
                            "Notification stream lagged; rebuilding from retained history"
                        );
                    }
                    // Subscribe atomically with the snapshot so events arriving
                    // during replay are delivered once, after the snapshot.
                    let subscription = app.history.subscribe_from(None);
                    let epoch = subscription.epoch;
                    receiver = subscription.receiver;
                    let floor = app.rollback_floor();
                    let mut events = vec![Event::default().event("reset").data("")];
                    events.extend(subscription.backlog.into_iter().flat_map(|(id, message)| {
                        let eligible = rollback_eligible(&message, id, floor);
                        notification_events(epoch, id, &message, false, eligible)
                    }));
                    (events, epoch)
                }
                Err(RecvError::Closed) => return None,
            };
            Some((
                tokio_stream::iter(events.into_iter().map(Ok)),
                (receiver, epoch, app),
            ))
        },
    )
    .flatten();

    backlog.chain(live)
}

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct NotificationFilters {
    status: bool,
    diagnostic: bool,
    tracing: bool,
}

impl NotificationFilters {
    fn visible(&self, kind: DisplayMessageKind) -> bool {
        match kind {
            DisplayMessageKind::Status => self.status,
            DisplayMessageKind::Diagnostic => self.diagnostic,
            DisplayMessageKind::Tracing => self.tracing,
            _ => true,
        }
    }
}

/// Serves the visible notification history, grouped by kind.
async fn copy_conversation(
    State(app): State<Arc<CompanionApp>>,
    Query(filters): Query<NotificationFilters>,
) -> Response {
    (
        [
            (header::CONTENT_TYPE, "text/markdown; charset=utf-8"),
            (header::CACHE_CONTROL, "no-store"),
        ],
        app.history
            .display_history_markdown(|kind| filters.visible(kind)),
    )
        .into_response()
}

/// Handles POST requests for chat messages.
async fn chat(
    State(app): State<Arc<CompanionApp>>,
    headers: HeaderMap,
    Form(form): Form<ChatForm>,
) -> impl IntoResponse {
    if let Err(status) = validate_local_origin(&headers) {
        return (status, "Request origin not allowed.").into_response();
    }

    if app.is_paused() {
        return (
            StatusCode::CONFLICT,
            "The companion is paused. Resume it before sending.",
        )
            .into_response();
    }
    let message = form.message.trim();
    if message.is_empty() {
        return (StatusCode::BAD_REQUEST, "Enter a message.").into_response();
    }
    if message.len() > 8_000 {
        return (
            StatusCode::PAYLOAD_TOO_LARGE,
            "Message exceeds the 8000-byte limit.",
        )
            .into_response();
    }

    match app.is_chat_message(message) {
        Ok(_) => {}
        Err(error) => return (StatusCode::BAD_REQUEST, error).into_response(),
    };

    let command = crate::chat_commands::ChatCommand::parse(message);
    let help_text = match &command {
        Some(Ok(crate::chat_commands::ChatCommand::Help)) => {
            Some(crate::chat_commands::HELP.to_owned())
        }
        Some(Ok(crate::chat_commands::ChatCommand::ListTools)) => {
            Some(crate::ai_tools::describe_tools())
        }
        Some(Ok(crate::chat_commands::ChatCommand::DescribeTool { name })) => {
            Some(crate::ai_tools::describe_tool(name).unwrap_or_else(|error| error))
        }
        _ => None,
    };
    if let Some(help_text) = help_text {
        return fragment_response(
            StatusCode::OK,
            templates::render_chat_help(message, &help_text),
            "chat help",
        );
    }
    match app.submit_user_input(message.to_owned()) {
        Ok(()) => fragment_response(StatusCode::OK, templates::render_chat_sent(), "chat status"),
        Err(error) => {
            app.notifier().notify(DisplayMessage::new(
                DisplayMessageKind::Warning,
                error.clone(),
            ));
            (StatusCode::SERVICE_UNAVAILABLE, error).into_response()
        }
    }
}

/// Clears the blocked chat state; the state SSE stream updates the page.
async fn resume_chat(State(app): State<Arc<CompanionApp>>, headers: HeaderMap) -> Response {
    if let Err(status) = validate_local_origin(&headers) {
        return (status, "Request origin not allowed.").into_response();
    }
    app.resume_if_blocked();
    StatusCode::NO_CONTENT.into_response()
}

async fn set_companion_pause(
    State(app): State<Arc<CompanionApp>>,
    headers: HeaderMap,
    Form(form): Form<PauseForm>,
) -> Response {
    if let Err(status) = validate_local_origin(&headers) {
        return (status, "Request origin not allowed.").into_response();
    }
    app.set_paused(form.paused);
    StatusCode::NO_CONTENT.into_response()
}

/// Streams the current chat state and subsequent changes as server-rendered HTML.
fn chat_state_stream(
    app: Arc<CompanionApp>,
) -> impl tokio_stream::Stream<Item = Result<Event, Infallible>> {
    futures_util::stream::unfold(
        (app.subscribe_chat_state(), true),
        |(mut receiver, initial)| async move {
            let chat_state = if initial || receiver.changed().await.is_ok() {
                Some(*receiver.borrow_and_update())
            } else {
                None
            }?;
            let html = templates::render_chat_state_content(chat_state).and_then(|status| {
                templates::render_chat_actions(chat_state).map(|actions| {
                    format!("<div id=\"chat-state\" hx-swap-oob=\"innerHTML\">{status}</div><div id=\"chat-actions\" hx-swap-oob=\"innerHTML\">{actions}</div>")
                })
            });
            let html = match html {
                Ok(html) => html,
                Err(error) => {
                    eprintln!("Could not render chat state: {error}");
                    "<div id=\"chat-state\" hx-swap-oob=\"innerHTML\">Chat status is unavailable. Refresh the page.</div>".to_owned()
                }
            };
            Some((Ok(Event::default().data(html)), (receiver, false)))
        },
    )
}

/// Streams the current game lifecycle state and subsequent changes as
/// server-rendered HTML.
fn lifecycle_state_stream(
    app: Arc<CompanionApp>,
) -> impl tokio_stream::Stream<Item = Result<Event, Infallible>> {
    futures_util::stream::unfold(
        (app.subscribe_lifecycle(), app, true),
        |(mut receiver, app, initial)| async move {
            if !initial && receiver.changed().await.is_err() {
                return None;
            }
            let lifecycle = receiver.borrow_and_update().clone();
            let html = templates::render_lifecycle_state_content(&lifecycle).and_then(|status| {
                let (personas, global_id) = app.ai.configurations.list_personas()
                    .map_err(|error| RenderError::new(&error))?;
                let selector = templates::render_persona_selector(&personas, global_id.as_deref(), &lifecycle, "")?;
                Ok(format!("<div id=\"lifecycle-state\" hx-swap-oob=\"innerHTML\">{status}</div><div id=\"persona-selector\" hx-swap-oob=\"innerHTML\">{selector}</div>"))
            });
            let html = match html {
                Ok(html) => html,
                Err(error) => {
                    eprintln!("Could not render lifecycle state: {error}");
                    "<div id=\"lifecycle-state\" hx-swap-oob=\"innerHTML\">Game status is unavailable. Refresh the page.</div>".to_owned()
                }
            };
            Some((Ok(Event::default().data(html)), (receiver, app, false)))
        },
    )
}

/// Handles POST requests to roll the conversation back to before one input.
/// The current editor text is included so dropped user requests can be put
/// ahead of it.
async fn rollback(
    State(app): State<Arc<CompanionApp>>,
    headers: HeaderMap,
    Path(id): Path<u64>,
    Form(form): Form<RollbackForm>,
) -> Response {
    if let Err(status) = validate_local_origin(&headers) {
        return (status, "Request origin not allowed.").into_response();
    }
    match app.rollback(NotificationId(id), form.message) {
        Ok(combined) => fragment_response(
            StatusCode::OK,
            templates::render_rollback_reply(&combined),
            "rollback reply",
        ),
        Err(error) => (StatusCode::CONFLICT, error).into_response(),
    }
}

/// Streams the rollback floor as it changes, so the page can drop Rollback
/// buttons that are no longer eligible. Named `rollback-floor` events carry
/// the floor's id, or nothing when there is no floor.
fn rollback_floor_stream(
    app: Arc<CompanionApp>,
) -> impl tokio_stream::Stream<Item = Result<Event, Infallible>> {
    futures_util::stream::unfold(
        (app.subscribe_rollback_floor(), true),
        |(mut receiver, initial)| async move {
            if !initial && receiver.changed().await.is_err() {
                return None;
            }
            let floor = *receiver.borrow_and_update();
            let data = floor.map(|id| id.0.to_string()).unwrap_or_default();
            Some((
                Ok(Event::default().event("rollback-floor").data(data)),
                (receiver, false),
            ))
        },
    )
}

async fn validate_local_request(request: Request<Body>, next: Next) -> Response {
    let host = request
        .headers()
        .get(header::HOST)
        .and_then(|value| value.to_str().ok());
    if host != Some(HTTP_HOST) {
        eprintln!("Host not allowed: {:?}", host);
        return (StatusCode::FORBIDDEN, "Host not allowed.").into_response();
    }

    let mut response = next.run(request).await;
    let headers = response.headers_mut();
    headers.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static(
            "default-src 'none'; script-src 'self'; style-src 'self'; connect-src 'self'; form-action 'self'; base-uri 'none'; frame-ancestors 'none'",
        ),
    );
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    headers.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    response
}

/// Rejects requests that appear to originate from a browser by checking for an ORIGIN header.
/// Plugin and CLI requests (which don't send ORIGIN) are allowed.
/// Returns an error response if the request appears browser-originated.
fn reject_browser_requests(headers: &HeaderMap) -> Option<Response> {
    if headers.contains_key(header::ORIGIN) {
        Some(plugin_event_response(
            StatusCode::FORBIDDEN,
            "rejected",
            "Browser-originated requests are not accepted.",
        ))
    } else {
        None
    }
}

/// Requires an Origin header that matches the expected local origin.
/// Returns an error status code when the header is missing or does not match.
/// Should be used on POST, PUT, PATCH, and DELETE requests to ensure they originate from the local origin.
fn validate_local_origin(headers: &HeaderMap) -> Result<(), StatusCode> {
    let origin = headers
        .get(header::ORIGIN)
        .and_then(|value| value.to_str().ok())
        .ok_or(StatusCode::FORBIDDEN)?;

    if origin != HTTP_ORIGIN {
        return Err(StatusCode::FORBIDDEN);
    }
    Ok(())
}

#[cfg(test)]
mod tests;
