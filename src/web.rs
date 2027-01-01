mod inspection;
mod management;
mod settings_window;
mod templates;

use std::{
    convert::Infallible,
    net::{Ipv4Addr, SocketAddr},
    num::NonZeroU16,
    sync::Arc,
};

use axum::{
    body::Body,
    extract::{DefaultBodyLimit, Form, Path, Query, State},
    http::{header, HeaderMap, HeaderValue, Request, StatusCode},
    middleware::{self, Next},
    response::{
        sse::{Event, KeepAlive},
        Html, IntoResponse, Redirect, Response, Sse,
    },
    routing::{get, post, put},
    Router,
};
use futures_util::{stream::BoxStream, StreamExt as _};
use serde::Deserialize;
use tokio::{
    net::TcpListener,
    sync::{broadcast::error::RecvError, watch},
    task::JoinHandle,
};

use crate::{
    ai_config::{supported_interaction_method_from_name, ConfigurationRepository},
    ai_providers::{self, built_in_provider_presets},
    app::{
        install::{InstallDialogEvent, InstallRequest},
        BudgetDialogEvent, CompanionApp,
    },
    budget::BudgetViolation,
    lua_install::InstallAction,
    notifications::{DisplayMessage, DisplayMessageKind, HistoryEvent, InputState, NotificationId},
    web::templates::{ConfigurationListItem, RenderError},
};

#[cfg(test)]
const HTTP_ORIGIN: &str = "http://127.0.0.1:3000";
#[cfg(test)]
const HTTP_HOST: &str = "127.0.0.1:3000";

#[derive(Deserialize)]
struct ChatForm {
    message: String,
}

#[derive(Deserialize)]
struct ChatFocusForm {
    #[serde(default)]
    enabled: bool,
}

#[derive(Deserialize)]
struct ThemeForm {
    theme: crate::settings::Theme,
}

#[derive(Deserialize)]
struct GlobalSettingsForm {
    currency_symbol: String,
    persona_id: String,
    model_id: String,
    action: String,
    #[serde(default)]
    budget_settings_present: Option<String>,
    #[serde(default)]
    budget_enforcement_enabled: Option<String>,
    #[serde(default)]
    pause_game_on_budget_violation: Option<String>,
    #[serde(default)]
    spending_limit: Option<String>,
    #[serde(default)]
    expenditure: Option<String>,
    #[serde(default)]
    budget_original_expenditure: Option<String>,
}

#[derive(Deserialize)]
struct BudgetDialogForm {
    #[serde(default)]
    mode: String,
    #[serde(default)]
    action: Option<String>,
    expenditure: String,
    spending_limit: String,
}

#[derive(Deserialize)]
struct BudgetResetForm {
    /// Which settings surface the request came from, so the refreshed card keeps
    /// its variant (Global settings shows the enforcement options).
    budget_context: String,
}

#[derive(Deserialize)]
struct RollbackForm {
    /// The current contents of the chat editor, from `hx-include`.
    message: String,
}

#[derive(Deserialize)]
struct PersonaSelectionForm {
    id: String,
    session_id: Option<String>,
}

#[derive(Deserialize)]
struct PauseForm {
    paused: bool,
}

#[derive(Deserialize)]
struct ModelDiscoveryForm {
    interaction_method: Option<String>,
    url: Option<String>,
    provider_id: Option<String>,
    draft_number: Option<u64>,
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

/// The install dialog's primary button, as `InstallAction::key()`, plus the
/// acknowledgement checkbox required before overwriting locally modified files.
#[derive(Deserialize)]
struct InstallAcceptForm {
    action: String,
    confirm: Option<String>,
}

/// Emits INFO tracing for HTTP requests and responses when enabled by `--trace-http`.
/// Handle for the running HTTP server task. Dropping this does not stop the server;
/// call [`HttpServerHandle::shutdown`] first.
pub struct HttpServerHandle {
    task: JoinHandle<Result<(), std::io::Error>>,
    shutdown_tx: watch::Sender<bool>,
}

impl HttpServerHandle {
    /// Signal the server to stop accepting new connections and await its task.
    /// Returns the server task's result.
    pub async fn shutdown(self) -> Result<(), std::io::Error> {
        let _ = self.shutdown_tx.send(true);
        self.task.await.unwrap_or_else(|join_err| {
            Err(std::io::Error::other(format!(
                "HTTP server task panicked: {join_err}"
            )))
        })
    }
}

/// Bind the loopback listener, start the HTTP server task, and return the
/// bound address and a handle for lifecycle management.
///
/// Uses `port_override` when given, otherwise lets the OS assign a port.
/// The listener is bound and ready to accept connections before this returns.
pub async fn start_http_server(
    app: Arc<CompanionApp>,
    port_override: Option<NonZeroU16>,
    enable_request_tracing: bool,
) -> anyhow::Result<(SocketAddr, HttpServerHandle)> {
    let address = SocketAddr::from((
        Ipv4Addr::LOCALHOST,
        port_override.map_or(0, NonZeroU16::get),
    ));
    let listener = TcpListener::bind(address).await.map_err(|e| {
        anyhow::anyhow!("Could not bind the localhost HTTP listener at {address}: {e}")
    })?;
    let bound_addr = listener
        .local_addr()
        .map_err(|e| anyhow::anyhow!("Could not read listener address: {e}"))?;

    let service = if enable_request_tracing {
        with_request_tracing(router(app, bound_addr.port()))
    } else {
        router(app, bound_addr.port())
    };

    let (shutdown_tx, shutdown_rx) = watch::channel(false);
    let task = tokio::spawn(async move {
        axum::serve(listener, service)
            .with_graceful_shutdown(async move {
                let mut rx = shutdown_rx;
                let _ = rx.wait_for(|v| *v).await;
            })
            .await
    });

    Ok((bound_addr, HttpServerHandle { task, shutdown_tx }))
}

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

/// Builds the local-only HTTP router for the listener's selected port.
pub fn router(app: Arc<CompanionApp>, port: u16) -> Router {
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
        .route(
            "/management/:kind",
            post(management::apply).layer(DefaultBodyLimit::max(2 * 1024 * 1024)),
        )
        .route("/ai-keys", get(management::keys_page))
        .route(
            "/ai-keys/:id",
            post(management::save_key).layer(DefaultBodyLimit::max(16_384)),
        )
        .route("/ai-keys/:id/delete", post(management::delete_key))
        .route(
            "/ai-keys/unassigned/delete",
            post(management::delete_unassigned_keys),
        )
        .route("/ai-providers", get(providers_page))
        .route("/ai-personas", get(personas_page))
        .route("/knowledge", get(knowledge_page))
        .route("/licenses", get(licenses_page))
        .route("/settings", get(settings_window::page))
        .route("/settings-events", get(settings_window::events))
        .route("/api/settings-window", post(settings_window::save))
        .route(
            "/fragments/navigation/models",
            get(navigation_models).put(select_navigation_model),
        )
        .route(
            "/fragments/navigation/fortress-personas",
            get(navigation_fortress_personas),
        )
        .route("/fragments/fortress-settings", get(fortress_settings))
        .route("/api/fortress-settings", post(save_fortress_settings))
        .route("/fragments/global-settings", get(global_settings))
        .route("/api/global-settings", post(save_global_settings))
        .route("/api/budget", post(save_budget_dialog))
        .route("/api/budget/reset", post(reset_budget_expenditure))
        .route(
            "/api/budget/disable-enforcement",
            post(disable_budget_enforcement),
        )
        .route("/install/accept", post(install_accept))
        .route("/install/dismiss", post(install_dismiss))
        .route("/install/check", post(install_check))
        .route("/fragments/help/system-text", get(help_system_text))
        .route("/fragments/help/about", get(help_about))
        .route(
            "/fragments/help/tool-descriptions",
            get(help_tool_descriptions),
        )
        .route("/chat", post(chat))
        .route("/settings/chat-focus", post(save_chat_focus))
        .route("/settings/theme", post(save_theme))
        .route("/chat/resume", post(resume_chat))
        .route("/api/companion-pause", put(set_companion_pause))
        .route(
            "/fragments/ai-personas/fortress",
            post(select_fortress_persona_fragment),
        )
        .route("/conversation.md", get(copy_conversation))
        .route("/rollback/:id", post(rollback))
        .route("/api/provider-presets", get(list_provider_presets))
        .route(
            "/fragments/ai-configurations/:id/models",
            post(discover_configuration_models),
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
        .route("/assets/preferences.js", get(preferences_script))
        .route("/assets/settings.js", get(settings_script))
        .route("/assets/dfcompanion-logo.svg", get(logo))
        .route("/assets/favicon.svg", get(favicon_svg))
        .route("/assets/favicon.ico", get(favicon_ico))
        .layer(middleware::from_fn_with_state(
            app.clone(),
            settings_window::announce_changes,
        ))
        .layer(middleware::from_fn_with_state(
            format!("127.0.0.1:{port}"),
            validate_local_request,
        ))
        .with_state(app)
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
            Ok(ConfigurationListItem::from_configuration(
                &configuration,
                api_key_saved,
            ))
        })
        .collect::<Result<Vec<_>, RenderError>>()?;
    Ok((items, active_id))
}

fn estimated_cost_view_with_currency(
    app: &CompanionApp,
    currency_symbol: &str,
) -> templates::EstimatedCostView {
    let enforcement_enabled = app.settings.budget_enforcement_enabled().unwrap_or(true);
    let spending_limit = app
        .settings
        .spending_limit()
        .unwrap_or(crate::budget::DEFAULT_SPENDING_LIMIT);
    templates::EstimatedCostView::new(
        &app.budget_status(),
        enforcement_enabled,
        spending_limit,
        currency_symbol,
    )
}

fn estimated_cost_view(app: &CompanionApp) -> templates::EstimatedCostView {
    let currency_symbol = app
        .settings
        .currency_symbol()
        .unwrap_or_else(|_| crate::settings::DEFAULT_CURRENCY_SYMBOL.to_owned());
    estimated_cost_view_with_currency(app, &currency_symbol)
}

/// Handles GET requests for the index page.
async fn index(State(app): State<Arc<CompanionApp>>) -> Response {
    let _ = app.ensure_budget_loaded().await;
    let budget_dialog = if app.is_budget_paused() {
        budget_dialog_view(&app)
    } else {
        None
    };
    let install = templates::InstallViews::new(&app.install_status());
    match (
        configuration_items(&app.ai.configurations),
        app.ai.configurations.list_personas(),
        app.settings.chat_autofocus(),
        app.settings.theme(),
        app.settings.currency_symbol(),
    ) {
        (
            Ok((items, active_id)),
            Ok((personas, global_id)),
            Ok(chat_autofocus),
            Ok(theme),
            Ok(currency_symbol),
        ) => fragment_response(
            StatusCode::OK,
            templates::render_index(
                &items,
                active_id.as_deref(),
                app.chat_state(),
                &app.lifecycle(),
                &personas,
                global_id.as_deref(),
                (
                    chat_autofocus,
                    theme,
                    estimated_cost_view_with_currency(&app, &currency_symbol),
                ),
                budget_dialog,
                install,
            ),
            "page",
        ),
        (Err(err), _, _, _, _) => render_error_response("index", err),
        (_, Err(err), _, _, _)
        | (_, _, Err(err), _, _)
        | (_, _, _, Err(err), _)
        | (_, _, _, _, Err(err)) => render_error_response("index", RenderError::new(&err)),
    }
}

async fn save_chat_focus(
    State(app): State<Arc<CompanionApp>>,
    headers: HeaderMap,
    Form(form): Form<ChatFocusForm>,
) -> Response {
    if let Err(status) = validate_local_origin(&headers) {
        return (status, "Request origin not allowed.").into_response();
    }
    match app.settings.set_chat_autofocus(form.enabled) {
        Ok(()) if !is_htmx_request(&headers) => Redirect::to("/").into_response(),
        Ok(()) => Html(format!(
            "<span data-preference-value=\"{}\"></span><span id=\"chat-focus-preference\" data-enabled=\"{}\" hx-swap-oob=\"outerHTML\" hidden></span>",
            form.enabled, form.enabled
        ))
        .into_response(),
        Err(error) => {
            eprintln!("Could not save chat focus setting: {error}");
            if app.is_read_only() {
                (StatusCode::FORBIDDEN, "The chat focus setting cannot be changed in read-only mode.").into_response()
            } else {
                (StatusCode::INTERNAL_SERVER_ERROR, "Could not save the chat focus setting. Your previous setting is still active.").into_response()
            }
        }
    }
}

async fn save_theme(
    State(app): State<Arc<CompanionApp>>,
    headers: HeaderMap,
    Form(form): Form<ThemeForm>,
) -> Response {
    if let Err(status) = validate_local_origin(&headers) {
        return (status, "Request origin not allowed.").into_response();
    }
    match app.settings.set_theme(form.theme) {
        Ok(()) if !is_htmx_request(&headers) => Redirect::to("/").into_response(),
        Ok(()) => Html(format!(
            "<span data-preference-value=\"{}\"></span>",
            form.theme.key()
        ))
        .into_response(),
        Err(error) => {
            eprintln!("Could not save theme setting: {error}");
            if app.is_read_only() {
                (
                    StatusCode::FORBIDDEN,
                    "The theme cannot be changed in read-only mode.",
                )
                    .into_response()
            } else {
                (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "Could not save the theme. Your previous theme is still active.",
                )
                    .into_response()
            }
        }
    }
}

fn is_htmx_request(headers: &HeaderMap) -> bool {
    headers
        .get("hx-request")
        .is_some_and(|value| value == "true")
}

fn management_redirect(view: &str) -> Response {
    let mut query = url::form_urlencoded::Serializer::new(String::new());
    query.append_pair("manage", view);
    let mut response = Redirect::to(&format!("/?{}", query.finish())).into_response();
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
        .headers_mut()
        .insert(header::VARY, HeaderValue::from_static("HX-Request"));
    response
}

fn vary_management_response(mut response: Response) -> Response {
    response
        .headers_mut()
        .insert(header::VARY, HeaderValue::from_static("HX-Request"));
    response
}

/// Handles GET requests for the AI configurations page.
async fn configurations_page(State(app): State<Arc<CompanionApp>>, headers: HeaderMap) -> Response {
    if !is_htmx_request(&headers) {
        return management_redirect("/ai-configurations");
    }
    vary_management_response(management::page(
        &app,
        crate::ai_config::ManagementKind::Models,
        false,
        false,
    ))
}

async fn providers_page(State(app): State<Arc<CompanionApp>>, headers: HeaderMap) -> Response {
    if !is_htmx_request(&headers) {
        return management_redirect("/ai-providers");
    }
    vary_management_response(management::page(
        &app,
        crate::ai_config::ManagementKind::Providers,
        false,
        false,
    ))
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
                let selector =
                    templates::render_active_configuration(&items, active_id.as_deref(), false)?;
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
    if let Err(error) = apply_active_model(&app, &form.id).await {
        return navigation_models_response(&app, StatusCode::BAD_REQUEST, &error, false);
    }
    navigation_models_response(&app, StatusCode::OK, "", true)
}

/// Saves the active model (empty for none) and applies what follows from it.
async fn apply_active_model(app: &Arc<CompanionApp>, id: &str) -> Result<(), String> {
    let id = (!id.is_empty()).then_some(id);
    app.ai.configurations.set_active(id)?;
    if id.is_some() {
        let _ = app.ensure_budget_loaded().await;
        app.enforce_budget_policy();
        orient_after_model_change(app);
    }
    Ok(())
}

/// Serves the Help dialog showing the system text sent with conversation
/// requests, including the Persona that applies to the current fortress.
async fn help_system_text(State(app): State<Arc<CompanionApp>>) -> Response {
    let lifecycle = app.lifecycle();
    let fortress_persona_id = (lifecycle.state == crate::game_state::LifecycleState::MapLoaded)
        .then_some(lifecycle.fortress_persona_id.as_deref())
        .flatten();
    let persona_text = match app
        .ai
        .configurations
        .active_persona_text(fortress_persona_id)
    {
        Ok(text) => text,
        Err(error) => return (StatusCode::SERVICE_UNAVAILABLE, error).into_response(),
    };
    fragment_response(
        StatusCode::OK,
        templates::render_help_system_text(&crate::ai::system_text_for_persona(&persona_text)),
        "system text help",
    )
}

/// Serves the About dialog body, with the application and script versions.
async fn help_about() -> Response {
    fragment_response(
        StatusCode::OK,
        templates::render_about_content(crate::lua_dist::displayed_version()),
        "about help",
    )
}

/// Serves the Help dialog showing the tool definitions sent with conversation
/// requests.
async fn help_tool_descriptions() -> Response {
    fragment_response(
        StatusCode::OK,
        templates::render_help_tool_descriptions(&crate::ai_tools::definitions()),
        "tool descriptions help",
    )
}

fn render_global_settings(app: &CompanionApp, error: &str) -> Result<String, RenderError> {
    let (configurations, active_id) = configuration_items(&app.ai.configurations)?;
    let (personas, global_id) = app
        .ai
        .configurations
        .list_personas()
        .map_err(|error| RenderError::new(&error))?;
    let currency_symbol = app
        .settings
        .currency_symbol()
        .map_err(|error| RenderError::new(&error))?;
    let budget_status = app.budget_status();
    let budget = templates::BudgetSafeguardView::global(
        app.settings
            .budget_enforcement_enabled()
            .map_err(|error| RenderError::new(&error))?,
        app.settings
            .pause_game_on_budget_violation()
            .map_err(|error| RenderError::new(&error))?,
        app.settings
            .spending_limit()
            .map_err(|error| RenderError::new(&error))?,
        budget_status.expenditure,
        &currency_symbol,
        budget_status.error,
    );
    templates::render_global_settings(
        &configurations,
        active_id.as_deref(),
        &personas,
        global_id
            .as_deref()
            .unwrap_or(crate::ai_config::DEFAULT_PERSONA_ID),
        &currency_symbol,
        budget,
        error,
    )
}

async fn global_settings(State(app): State<Arc<CompanionApp>>) -> Response {
    let _ = app.ensure_budget_loaded().await;
    fragment_response(
        StatusCode::OK,
        render_global_settings(&app, ""),
        "global settings",
    )
}

fn budget_dialog_view(app: &CompanionApp) -> Option<templates::BudgetDialogView> {
    let violation = app.current_budget_violation()?;
    let status = app.budget_status();
    let currency_symbol = app
        .settings
        .currency_symbol()
        .unwrap_or_else(|_| crate::settings::DEFAULT_CURRENCY_SYMBOL.to_owned());
    let spending_limit = app.settings.spending_limit().unwrap_or(0.0);
    Some(templates::BudgetDialogView::from_violation(
        &violation,
        &status,
        &currency_symbol,
        spending_limit,
    ))
}

fn render_budget_dialog_response(
    view: &templates::BudgetDialogView,
    status: StatusCode,
) -> Response {
    match templates::render_budget_dialog(view) {
        Ok(html) => (status, Html(html)).into_response(),
        Err(error) => render_error_response("budget dialog", error),
    }
}

fn global_settings_error_response(app: &CompanionApp, status: StatusCode, error: &str) -> Response {
    fragment_response(
        status,
        render_global_settings(app, error),
        "global settings",
    )
}

fn update_chat_after_global_settings(app: &CompanionApp) -> Result<String, RenderError> {
    let (configurations, active_id) = configuration_items(&app.ai.configurations)?;
    let mut html =
        templates::render_active_configuration(&configurations, active_id.as_deref(), true)?;
    let (personas, global_id) = app
        .ai
        .configurations
        .list_personas()
        .map_err(|error| RenderError::new(&error))?;
    let persona_selector =
        templates::render_persona_selector(&personas, global_id.as_deref(), &app.lifecycle(), "")?;
    html.push_str(&as_partial(
        &persona_selector,
        "#persona-selector",
        "innerHTML",
    ));
    html.push_str(&templates::render_estimated_cost_update(
        &estimated_cost_view(app),
    )?);
    Ok(html)
}

/// Asks the worker to re-orient after a model change; a full queue is reported but does not
/// undo or block the saved selection.
fn orient_after_model_change(app: &CompanionApp) {
    if let Err(error) = app.orient() {
        tracing::warn!(%error, "Could not orient after changing the active model");
    }
}

enum GlobalSettingsSaveError {
    Selections(String),
    Currency(String),
    Budget(String),
}

#[derive(Clone)]
struct BudgetSettingsUpdate {
    enforcement_enabled: bool,
    pause_game: bool,
    spending_limit: f64,
    expenditure: Option<f64>,
}

async fn save_global_settings(
    State(app): State<Arc<CompanionApp>>,
    headers: HeaderMap,
    Form(form): Form<GlobalSettingsForm>,
) -> Response {
    if let Err(status) = validate_local_origin(&headers) {
        return (status, "Request origin not allowed.").into_response();
    }
    if !matches!(form.action.as_str(), "apply" | "ok") {
        return global_settings_error_response(
            &app,
            StatusCode::BAD_REQUEST,
            "Choose Apply or OK.",
        );
    }
    if app.is_read_only() {
        return global_settings_error_response(
            &app,
            StatusCode::FORBIDDEN,
            "Global settings cannot be changed in read-only mode.",
        );
    }
    let currency_symbol = match crate::settings::normalize_currency_symbol(&form.currency_symbol) {
        Ok(symbol) => symbol,
        Err(_) => {
            return global_settings_error_response(
                &app,
                StatusCode::BAD_REQUEST,
                "Choose one of the listed currency symbols.",
            )
        }
    };
    let budget_update = if form.budget_settings_present.is_some() {
        let spending_limit = match form
            .spending_limit
            .as_deref()
            .ok_or_else(|| "Enter a spending limit.".to_owned())
            .and_then(crate::budget::parse_spending_limit)
        {
            Ok(limit) => limit,
            Err(error) => {
                return global_settings_error_response(&app, StatusCode::BAD_REQUEST, &error);
            }
        };
        let expenditure_text = form.expenditure.as_deref().unwrap_or("");
        let expenditure = match crate::budget::parse_expenditure(expenditure_text) {
            Ok(value) => value,
            Err(error) => {
                return global_settings_error_response(&app, StatusCode::BAD_REQUEST, &error);
            }
        };
        let changed = form
            .budget_original_expenditure
            .as_deref()
            .is_none_or(|original| original.trim() != expenditure_text.trim());
        Some(BudgetSettingsUpdate {
            enforcement_enabled: form.budget_enforcement_enabled.is_some(),
            pause_game: form.pause_game_on_budget_violation.is_some(),
            spending_limit,
            expenditure: changed.then_some(expenditure),
        })
    } else {
        None
    };
    let model_selected = !form.model_id.is_empty();
    let worker = app.clone();
    let budget_for_save = budget_update.clone();
    let result = tokio::task::spawn_blocking(move || -> Result<(), GlobalSettingsSaveError> {
        let model_id = model_selected.then_some(form.model_id.as_str());
        worker
            .ai
            .configurations
            .set_global_selections(crate::ai_config::GlobalSelections {
                active_model: model_id,
                default_persona: Some(&form.persona_id),
            })
            .map_err(GlobalSettingsSaveError::Selections)?;
        worker
            .settings
            .set_currency_symbol(&currency_symbol)
            .map_err(GlobalSettingsSaveError::Currency)?;
        if let Some(budget) = &budget_for_save {
            worker
                .settings
                .set_budget_enforcement_enabled(budget.enforcement_enabled)
                .and_then(|_| worker.settings.set_spending_limit(budget.spending_limit))
                .and_then(|_| {
                    worker
                        .settings
                        .set_pause_game_on_budget_violation(budget.pause_game)
                })
                .map_err(GlobalSettingsSaveError::Budget)?;
        }
        Ok(())
    })
    .await;
    match result {
        Ok(Ok(())) => {}
        Ok(Err(GlobalSettingsSaveError::Selections(error))) => {
            return global_settings_error_response(&app, StatusCode::BAD_REQUEST, &error);
        }
        Ok(Err(GlobalSettingsSaveError::Currency(error))) => {
            tracing::error!(%error, "Could not save currency symbol");
            return global_settings_error_response(
                &app,
                StatusCode::INTERNAL_SERVER_ERROR,
                "The currency symbol could not be saved. Other global settings may have been saved; reopen the dialog to check.",
            );
        }
        Ok(Err(GlobalSettingsSaveError::Budget(error))) => {
            tracing::error!(%error, "Could not save budget settings");
            return global_settings_error_response(&app, StatusCode::INTERNAL_SERVER_ERROR, &error);
        }
        Err(error) => {
            tracing::error!(%error, "Global settings save task failed");
            return global_settings_error_response(
                &app,
                StatusCode::INTERNAL_SERVER_ERROR,
                "Could not confirm the save. Reopen Global settings to check saved settings before retrying.",
            );
        }
    }
    if let Some(expenditure) = budget_update.as_ref().and_then(|budget| budget.expenditure) {
        if let Err(error) = app.set_budget_expenditure(expenditure).await {
            tracing::error!(%error, "Could not save estimated expenditure");
            return global_settings_error_response(
                &app,
                StatusCode::INTERNAL_SERVER_ERROR,
                "Budget enforcement settings were saved, but estimated expenditure could not be saved. Other global settings may also have been saved; reopen the dialog to check.",
            );
        }
    }
    app.evaluate_disabled_budget_warning();
    let _ = app.ensure_budget_loaded().await;
    app.refresh_budget_status();
    app.enforce_budget_policy();
    if model_selected {
        orient_after_model_change(&app);
    }
    let include_chat_updates = headers
        .get("hx-current-url")
        .and_then(|value| value.to_str().ok())
        .and_then(|value| url::Url::parse(value).ok())
        .is_none_or(|url| url.path() == "/");
    match render_global_settings(&app, "").and_then(|form_html| {
        if include_chat_updates {
            Ok(format!(
                "{form_html}{}",
                update_chat_after_global_settings(&app)?
            ))
        } else {
            Ok(form_html)
        }
    }) {
        Ok(html) => (StatusCode::OK, Html(html)).into_response(),
        Err(error) => {
            eprintln!("Could not render global settings: {error}");
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                "Changes were saved, but the dialog could not refresh. Close and reopen it before making further changes.",
            )
                .into_response()
        }
    }
}

fn fallback_budget_dialog_view(app: &CompanionApp, mode: &str) -> templates::BudgetDialogView {
    let status = app.budget_status();
    let currency_symbol = app
        .settings
        .currency_symbol()
        .unwrap_or_else(|_| crate::settings::DEFAULT_CURRENCY_SYMBOL.to_owned());
    let spending_limit = app.settings.spending_limit().unwrap_or(0.0);
    let violation = if mode == "storage" {
        BudgetViolation::Storage("Budget storage is unavailable.".to_owned())
    } else {
        BudgetViolation::LimitReached {
            expenditure: status.expenditure,
            limit: spending_limit,
        }
    };
    templates::BudgetDialogView::from_violation(
        &violation,
        &status,
        &currency_symbol,
        spending_limit,
    )
}

fn close_budget_dialog_response() -> Response {
    let mut response = StatusCode::NO_CONTENT.into_response();
    response.headers_mut().insert(
        header::HeaderName::from_static("hx-trigger"),
        HeaderValue::from_static("budget-dialog-close"),
    );
    response
}

async fn save_budget_dialog(
    State(app): State<Arc<CompanionApp>>,
    headers: HeaderMap,
    Form(form): Form<BudgetDialogForm>,
) -> Response {
    if let Err(status) = validate_local_origin(&headers) {
        return (status, "Request origin not allowed.").into_response();
    }
    let base =
        budget_dialog_view(&app).unwrap_or_else(|| fallback_budget_dialog_view(&app, &form.mode));
    if app.is_read_only() {
        return render_budget_dialog_response(
            &base
                .with_inputs(&form.expenditure, &form.spending_limit)
                .with_error("Budget settings cannot be changed in read-only mode.".to_owned()),
            StatusCode::FORBIDDEN,
        );
    }
    let expenditure = match crate::budget::parse_expenditure(&form.expenditure) {
        Ok(value) => value,
        Err(error) => {
            return render_budget_dialog_response(
                &base
                    .with_inputs(&form.expenditure, &form.spending_limit)
                    .with_error(error),
                StatusCode::BAD_REQUEST,
            )
        }
    };
    let spending_limit = match crate::budget::parse_spending_limit(&form.spending_limit) {
        Ok(value) => value,
        Err(error) => {
            return render_budget_dialog_response(
                &base
                    .with_inputs(&form.expenditure, &form.spending_limit)
                    .with_error(error),
                StatusCode::BAD_REQUEST,
            )
        }
    };
    let current_limit = app
        .settings
        .spending_limit()
        .unwrap_or(crate::budget::DEFAULT_SPENDING_LIMIT);
    let current_expenditure = app.budget_status().expenditure;
    if spending_limit != current_limit {
        if let Err(error) = app.settings.set_spending_limit(spending_limit) {
            tracing::error!(%error, "Could not save spending limit from budget dialog");
            return render_budget_dialog_response(
                &base
                    .with_inputs(&form.expenditure, &form.spending_limit)
                    .with_error(error),
                StatusCode::INTERNAL_SERVER_ERROR,
            );
        }
    }
    if expenditure != current_expenditure {
        if let Err(error) = app.set_budget_expenditure(expenditure).await {
            tracing::error!(%error, "Could not save estimated expenditure from budget dialog");
            return render_budget_dialog_response(
                &base
                    .with_inputs(&form.expenditure, &form.spending_limit)
                    .with_error(error),
                StatusCode::INTERNAL_SERVER_ERROR,
            );
        }
    }
    app.refresh_budget_status();
    app.evaluate_disabled_budget_warning();
    app.enforce_budget_policy();
    let action = form.action.as_deref().unwrap_or("save");
    if form.mode == "exhausted" && matches!(action, "continue" | "ok") {
        if action == "continue" && app.current_budget_violation().is_none() {
            let _ = app.resume_processing().await;
        }
        return close_budget_dialog_response();
    }
    render_budget_dialog_response(
        &base.with_saved(expenditure, spending_limit),
        StatusCode::OK,
    )
}

/// The spending-safeguard card for a settings surface, from current state.
fn budget_safeguard_view(app: &CompanionApp, context: &str) -> templates::BudgetSafeguardView {
    let status = app.budget_status();
    let currency_symbol = app
        .settings
        .currency_symbol()
        .unwrap_or_else(|_| crate::settings::DEFAULT_CURRENCY_SYMBOL.to_owned());
    let spending_limit = app
        .settings
        .spending_limit()
        .unwrap_or(crate::budget::DEFAULT_SPENDING_LIMIT);
    if context == "global" {
        templates::BudgetSafeguardView::global(
            app.settings.budget_enforcement_enabled().unwrap_or(false),
            app.settings
                .pause_game_on_budget_violation()
                .unwrap_or(false),
            spending_limit,
            status.expenditure,
            &currency_symbol,
            status.error.clone(),
        )
    } else {
        templates::BudgetSafeguardView::dialog(
            true,
            crate::budget::format_amount(spending_limit),
            crate::budget::format_amount(status.expenditure),
            &currency_symbol,
        )
    }
}

/// Resets the cumulative estimated expenditure to zero immediately (after the
/// browser's confirmation) and returns the refreshed spending-safeguard card.
/// It persists `dfcompanion-budget.json` but never resumes AI processing; the
/// spending-limit dialog still requires an explicit resume or a new prompt.
async fn reset_budget_expenditure(
    State(app): State<Arc<CompanionApp>>,
    headers: HeaderMap,
    Form(form): Form<BudgetResetForm>,
) -> Response {
    if let Err(status) = validate_local_origin(&headers) {
        return (status, "Request origin not allowed.").into_response();
    }
    if app.is_read_only() {
        let view = budget_safeguard_view(&app, &form.budget_context)
            .with_error("Budget settings cannot be changed in read-only mode.".to_owned());
        return render_budget_safeguard_card_response(view, StatusCode::FORBIDDEN);
    }
    let _ = app.ensure_budget_loaded().await;
    if let Err(error) = app.set_budget_expenditure(0.0).await {
        tracing::error!(%error, "Could not reset estimated expenditure");
        let view = budget_safeguard_view(&app, &form.budget_context).with_error(format!(
            "Cumulative estimated expenditure could not be reset: {error}"
        ));
        return render_budget_safeguard_card_response(view, StatusCode::INTERNAL_SERVER_ERROR);
    }
    app.refresh_budget_status();
    render_budget_safeguard_card_response(
        budget_safeguard_view(&app, &form.budget_context),
        StatusCode::OK,
    )
}

fn render_budget_safeguard_card_response(
    view: templates::BudgetSafeguardView,
    status: StatusCode,
) -> Response {
    match templates::render_budget_safeguard_card(&view) {
        Ok(html) => (status, Html(html)).into_response(),
        Err(error) => {
            tracing::error!(%error, "Could not render the spending safeguard card");
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                "Could not refresh the spending safeguard.",
            )
                .into_response()
        }
    }
}

async fn disable_budget_enforcement(
    State(app): State<Arc<CompanionApp>>,
    headers: HeaderMap,
) -> Response {
    if let Err(status) = validate_local_origin(&headers) {
        return (status, "Request origin not allowed.").into_response();
    }
    let base =
        budget_dialog_view(&app).unwrap_or_else(|| fallback_budget_dialog_view(&app, "pricing"));
    if app.is_read_only() {
        return render_budget_dialog_response(
            &base.with_error("Budget settings cannot be changed in read-only mode.".to_owned()),
            StatusCode::FORBIDDEN,
        );
    }
    if let Err(error) = app.settings.set_budget_enforcement_enabled(false) {
        tracing::error!(%error, "Could not disable budget enforcement");
        return render_budget_dialog_response(
            &base.with_error(error),
            StatusCode::INTERNAL_SERVER_ERROR,
        );
    }
    app.refresh_budget_status();
    app.evaluate_disabled_budget_warning();
    render_budget_dialog_response(&base.with_disabled(), StatusCode::OK)
}

async fn knowledge_page(State(app): State<Arc<CompanionApp>>) -> Response {
    let articles = match app.ai.knowledge.articles() {
        Ok(articles) => articles,
        Err(error) => return (StatusCode::SERVICE_UNAVAILABLE, error).into_response(),
    };
    fragment_response(
        StatusCode::OK,
        app.settings
            .theme()
            .map_err(|error| RenderError::new(&error))
            .and_then(|theme| {
                templates::render_knowledge_page(
                    &articles,
                    app.ai.knowledge.live_loading_enabled(),
                    theme,
                )
            }),
        "knowledge page",
    )
}

async fn licenses_page(State(app): State<Arc<CompanionApp>>) -> Response {
    fragment_response(
        StatusCode::OK,
        app.settings
            .theme()
            .map_err(|error| RenderError::new(&error))
            .and_then(templates::render_licenses_page),
        "licenses page",
    )
}

async fn personas_page(State(app): State<Arc<CompanionApp>>, headers: HeaderMap) -> Response {
    if !is_htmx_request(&headers) {
        return management_redirect("/ai-personas");
    }
    vary_management_response(management::page(
        &app,
        crate::ai_config::ManagementKind::Personas,
        false,
        false,
    ))
}

async fn apply_fortress_persona(
    app: &CompanionApp,
    id: &str,
    session_id: &str,
) -> Result<(), (StatusCode, String)> {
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
    app.set_fortress_persona(persona_id, session_id)
        .await
        .map_err(|error| (StatusCode::BAD_REQUEST, error))
}

async fn navigation_fortress_personas(State(app): State<Arc<CompanionApp>>) -> Response {
    fortress_persona_menu_response(&app, StatusCode::OK, "", false)
}

async fn fortress_settings(State(app): State<Arc<CompanionApp>>) -> Response {
    let lifecycle = app.lifecycle();
    let settings = app.subscribe_checkin_settings().borrow().clone();
    let Some(settings) = settings.filter(|settings| {
        lifecycle.state == crate::game_state::LifecycleState::MapLoaded
            && lifecycle.session_id.as_deref() == Some(settings.session_id.as_str())
    }) else {
        // Render the disabled state instead of a non-2xx body, so the dialog
        // always gets content and never stays on its "Loading..." text.
        return fragment_response(
            StatusCode::OK,
            templates::render_fortress_settings_unavailable(),
            "fortress settings",
        );
    };
    match app.ai.configurations.list_personas() {
        Ok((personas, global_id)) => fragment_response(
            StatusCode::OK,
            templates::render_fortress_settings(
                &personas,
                global_id.as_deref(),
                &lifecycle,
                &settings,
            ),
            "fortress settings",
        ),
        Err(error) => render_error_response("fortress settings", RenderError::new(&error)),
    }
}

#[derive(Deserialize)]
struct FortressSettingsForm {
    session_id: String,
    persona_id: String,
    event_turns: Option<String>,
    periodic_turns: Option<String>,
}

async fn save_fortress_settings(
    State(app): State<Arc<CompanionApp>>,
    headers: HeaderMap,
    Form(form): Form<FortressSettingsForm>,
) -> Response {
    if let Err(status) = validate_local_origin(&headers) {
        return (status, "Request origin not allowed.").into_response();
    }
    match app
        .save_fortress_settings(
            &form.session_id,
            &form.persona_id,
            form.event_turns.is_some(),
            form.periodic_turns.is_some(),
        )
        .await
    {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(error) => {
            app.refresh_checkin_settings();
            tracing::warn!(%error, "Could not save all fortress settings");
            (
                StatusCode::CONFLICT,
                format!("Settings may have been saved; reopen them to check. {error}"),
            )
                .into_response()
        }
    }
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
    let Some(session_id) = form.session_id.as_deref().filter(|id| !id.is_empty()) else {
        return fortress_persona_menu_response(
            &app,
            StatusCode::CONFLICT,
            "The fortress session is missing. Reopen the Persona selection.",
            false,
        );
    };
    match apply_fortress_persona(&app, &form.id, session_id).await {
        Ok(()) => fortress_persona_menu_response(&app, StatusCode::OK, "", true),
        Err((status, error)) => fortress_persona_menu_response(&app, status, &error, false),
    }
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

/// Handles GET requests for the list of built-in AI provider presets.
async fn list_provider_presets() -> Response {
    match built_in_provider_presets() {
        Ok(providers) => {
            ([(header::CACHE_CONTROL, "no-store")], axum::Json(providers)).into_response()
        }
        Err(error) => {
            eprintln!("{error}");
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                "Could not load built-in AI provider presets.",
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
    let response_id = match (id.as_str(), form.draft_number) {
        ("new", Some(number)) => format!("new-{number}"),
        _ => id.clone(),
    };
    let target = if id == "new" {
        form.provider_id
            .as_deref()
            .filter(|id| !id.is_empty())
            .ok_or_else(|| "Choose a provider before discovering models.".to_owned())
            .and_then(|provider_id| {
                app.ai
                    .configurations
                    .discovery_target_for_provider(provider_id)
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
        })
    };
    let target = match target {
        Ok(target) => target,
        Err(error) => {
            return fragment_response(
                StatusCode::OK,
                templates::render_model_discovery_result(&response_id, &[], &error),
                "model discovery",
            )
        }
    };
    let (models, message) = match ai_providers::discover_models(target).await {
        Ok(models) => (models, String::new()),
        Err(error) => (Vec::new(), error),
    };
    fragment_response(
        StatusCode::OK,
        templates::render_model_discovery_result(&response_id, &models, &message),
        "model discovery",
    )
}

fn as_partial(html: &str, target: &str, swap: &str) -> String {
    format!("\n<hx-partial hx-target=\"{target}\" hx-swap=\"{swap}\">{html}</hx-partial>\n")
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

async fn preferences_script() -> impl IntoResponse {
    (
        [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")],
        include_str!("web/static/preferences.js"),
    )
}

async fn settings_script() -> impl IntoResponse {
    (
        [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")],
        include_str!("web/static/settings.js"),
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

async fn logo() -> impl IntoResponse {
    (
        [(header::CONTENT_TYPE, "image/svg+xml")],
        include_str!("web/static/dfcompanion-logo.svg"),
    )
}

/// Serves the simplified, higher-contrast favicon derived from the logo.
async fn favicon_svg() -> impl IntoResponse {
    (
        [(header::CONTENT_TYPE, "image/svg+xml")],
        include_str!("web/static/favicon.svg"),
    )
}

/// Fallback favicon with 16, 24, 32 and 48 px PNG frames for browsers that do
/// not use SVG icons.
async fn favicon_ico() -> impl IntoResponse {
    (
        [(header::CONTENT_TYPE, "image/x-icon")],
        include_bytes!("web/static/favicon.ico"),
    )
}

/// Turns a recorded notification into the HTML list item the page appends.
/// `live` is false while replaying history, so replays never beep. The SSE
/// event id is `epoch:id`, so a reconnecting browser's `Last-Event-ID` always
/// names both the entry and the log generation it came from.
/// Whether a notification should offer a rollback button: only user inputs at
/// or after the rollback floor are still eligible.
fn rollback_eligible(message: &DisplayMessage, id: u64, floor: Option<NotificationId>) -> bool {
    message.kind() == DisplayMessageKind::User
        && message.input_state().is_some()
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
    if message.beep() && live {
        events.push(Event::default().event("beep").data(""));
    }
    events
}

/// The replacement card for a notification whose content changed, such as when
/// automatic prompt text is attached.
fn notification_update_events(
    id: u64,
    message: &DisplayMessage,
    rollback_eligible: bool,
) -> Vec<Event> {
    let html = match templates::render_notification_update(id, message, rollback_eligible) {
        Ok(html) => html,
        Err(error) => {
            eprintln!("Could not render updated notification: {error}");
            return Vec::new();
        }
    };
    vec![Event::default().data(html)]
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
    session_id: String,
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
    match app
        .set_checkin_event_turns(&form.session_id, form.event_turns.is_some())
        .await
    {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(error) => {
            app.refresh_checkin_settings();
            app.notifier().notify(DisplayMessage::new(
                DisplayMessageKind::Warning,
                format!("Could not update urgent announcement responses: {error}"),
            ));
            (StatusCode::CONFLICT, error).into_response()
        }
    }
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
    let mut shutdown = app.shutdown_requested();
    let streams: Vec<BoxStream<'static, Result<Event, Infallible>>> = vec![
        notification_stream(app.clone(), headers).boxed(),
        chat_state_stream(app.clone()).boxed(),
        lifecycle_state_stream(app.clone()).boxed(),
        checkin_state_stream(app.clone()).boxed(),
        budget_status_stream(app.clone()).boxed(),
        budget_dialog_stream(app.clone()).boxed(),
        budget_warning_stream(app.clone()).boxed(),
        install_dialog_stream(app.clone()).boxed(),
        saved_selection_stream(app.clone()).boxed(),
        rollback_floor_stream(app).boxed(),
    ];
    // Graceful shutdown waits for open responses, so end the stream on shutdown
    // or a connected browser tab keeps the process alive.
    let events = futures_util::stream::select_all(streams).take_until(async move {
        let _ = shutdown.wait_for(|stop| *stop).await;
    });
    Sse::new(events).keep_alive(KeepAlive::default())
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
                Ok(HistoryEvent::Updated(id, message)) => {
                    let eligible = rollback_eligible(&message, id, app.rollback_floor());
                    (notification_update_events(id, &message, eligible), epoch)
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

/// Status messages are always shown, so they are not filterable here.
#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct NotificationFilters {
    diagnostic: bool,
    tracing: bool,
    automatic: bool,
}

impl NotificationFilters {
    fn includes(&self, kind: DisplayMessageKind) -> bool {
        match kind {
            DisplayMessageKind::Automatic => self.automatic,
            DisplayMessageKind::Diagnostic => self.diagnostic,
            DisplayMessageKind::Tracing => self.tracing,
            _ => true,
        }
    }
}

/// Serves the notification history that is currently visible in the browser,
/// grouped by kind, and reports the outcome in the conversation pane.
///
/// The report is a side effect of the request because the browser writes the
/// result to the clipboard itself; the notice is added after the transcript is
/// built so it never appears in the copy it accompanies.
async fn copy_conversation(
    State(app): State<Arc<CompanionApp>>,
    Query(filters): Query<NotificationFilters>,
) -> Response {
    let transcript = app
        .history
        .display_history_markdown(|kind| filters.includes(kind), filters.automatic);
    let notice = if transcript.is_empty() {
        "There is no conversation to copy."
    } else {
        "Conversation copied as Markdown."
    };
    app.notifier()
        .notify(DisplayMessage::new(DisplayMessageKind::Status, notice));
    (
        [
            (header::CONTENT_TYPE, "text/markdown; charset=utf-8"),
            (header::CACHE_CONTROL, "no-store"),
        ],
        transcript,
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

    let command = crate::chat_commands::ChatCommand::parse(message);
    if let Some(Err(error)) = &command {
        return (StatusCode::BAD_REQUEST, error.clone()).into_response();
    }
    if command.is_none() && app.is_paused() && !app.is_budget_paused() {
        return (
            StatusCode::CONFLICT,
            "The companion is paused. Resume it before sending.",
        )
            .into_response();
    }
    if matches!(
        command,
        Some(Ok(crate::chat_commands::ChatCommand::ClearHelp))
    ) {
        return fragment_response(
            StatusCode::OK,
            templates::render_chat_help_clear(),
            "chat help",
        );
    }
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
    match app.submit_user_input_checked(message.to_owned()).await {
        Ok(()) => fragment_response(StatusCode::OK, templates::render_chat_sent(), "chat status"),
        Err(error) if app.is_budget_paused() => {
            // The prompt was not queued; keeping a non-swapping error response
            // leaves the composed text in the editor.
            (StatusCode::CONFLICT, error).into_response()
        }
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
    if form.paused {
        app.set_paused(true);
    } else {
        let _ = app.resume_processing().await;
    }
    StatusCode::NO_CONTENT.into_response()
}

/// Keeps the main page's Persona, model and cost current after a save made
/// anywhere, including the Settings window.
fn saved_selection_stream(
    app: Arc<CompanionApp>,
) -> impl tokio_stream::Stream<Item = Result<Event, Infallible>> {
    // The page was just rendered, so only later differences are sent.
    let sent = render_saved_selections(&app).unwrap_or_default();
    let changes = settings_window::Changes::subscribe(&app);
    futures_util::stream::unfold(
        (app, changes, sent),
        |(app, mut changes, sent)| async move {
            loop {
                if !changes.next().await {
                    return None;
                }
                match render_saved_selections(&app) {
                    Ok(html) if html != sent => {
                        let event = Event::default().data(html.clone());
                        return Some((Ok(event), (app, changes, html)));
                    }
                    Ok(_) => {}
                    Err(error) => eprintln!("Could not render saved selections: {error}"),
                }
            }
        },
    )
}

fn render_saved_selections(app: &CompanionApp) -> Result<String, RenderError> {
    let (configurations, active_id) = configuration_items(&app.ai.configurations)?;
    let model =
        templates::render_active_configuration(&configurations, active_id.as_deref(), false)?
            .replacen(
                "id=\"active-configuration\"",
                "id=\"active-configuration\" hx-swap-oob=\"outerHTML\"",
                1,
            );
    let (personas, global_id) = app
        .ai
        .configurations
        .list_personas()
        .map_err(|error| RenderError::new(&error))?;
    let persona =
        templates::render_persona_selector(&personas, global_id.as_deref(), &app.lifecycle(), "")?;
    let cost = templates::render_estimated_cost_update(&estimated_cost_view(app))?;
    Ok(format!(
        "{model}<div id=\"persona-selector\" hx-swap-oob=\"innerHTML\">{persona}</div>{cost}"
    ))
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

/// Streams cumulative estimated expenditure and the spending limit when
/// enforcement is enabled.
fn budget_status_stream(
    app: Arc<CompanionApp>,
) -> impl tokio_stream::Stream<Item = Result<Event, Infallible>> {
    let receiver = app.subscribe_budget_status();
    futures_util::stream::unfold(
        (app, receiver, true),
        |(app, mut receiver, initial)| async move {
            if !initial && receiver.changed().await.is_err() {
                return None;
            }
            let _ = receiver.borrow_and_update();
            let view = estimated_cost_view(&app);
            let html = match templates::render_estimated_cost_update(&view) {
                Ok(html) => html,
                Err(error) => {
                    eprintln!("Could not render estimated AI cost: {error}");
                    "<div id=\"estimated-cost\" hx-swap-oob=\"innerHTML\">Estimated AI cost is unavailable. Refresh the page.</div>".to_owned()
                }
            };
            Some((Ok(Event::default().data(html)), (app, receiver, false)))
        },
    )
}

/// Sends a named event with freshly rendered dialog content when the spending
/// safeguard pauses processing. An empty payload closes the dialog.
fn budget_dialog_stream(
    app: Arc<CompanionApp>,
) -> impl tokio_stream::Stream<Item = Result<Event, Infallible>> {
    let receiver = app.subscribe_budget_dialog();
    futures_util::stream::unfold((app, receiver), |(app, mut receiver)| async move {
        loop {
            match receiver.recv().await {
                Ok(BudgetDialogEvent::Violation(violation)) => {
                    let status = app.budget_status();
                    let currency_symbol = app
                        .settings
                        .currency_symbol()
                        .unwrap_or_else(|_| crate::settings::DEFAULT_CURRENCY_SYMBOL.to_owned());
                    let spending_limit = app.settings.spending_limit().unwrap_or(0.0);
                    let view = templates::BudgetDialogView::from_violation(
                        &violation,
                        &status,
                        &currency_symbol,
                        spending_limit,
                    );
                    let html = templates::render_budget_dialog(&view).unwrap_or_else(|error| {
                            eprintln!("Could not render budget dialog: {error}");
                            "<div class=\"budget-dialog-body\"><h2 id=\"budget-dialog-title\">Spending safeguard paused AI processing</h2><p role=\"alert\">The budget dialog could not be displayed. Open Settings &gt; Global settings to edit the budget.</p><div class=\"budget-dialog-actions\"><button type=\"button\" data-budget-dialog-close>Close</button></div></div>".to_owned()
                        });
                    return Some((
                        Ok(Event::default().event("budget-dialog").data(html)),
                        (app, receiver),
                    ));
                }
                Ok(BudgetDialogEvent::Cleared) => {
                    return Some((
                        Ok(Event::default().event("budget-dialog").data("")),
                        (app, receiver),
                    ));
                }
                Err(RecvError::Lagged(_)) => continue,
                Err(RecvError::Closed) => return None,
            }
        }
    })
}

/// Streams the install dialog's contents as a named event so the browser can
/// open, refresh or close it without reloading the page.
///
/// The current status is sent as soon as this stream is subscribed. Detection
/// usually finishes during startup, before the browser has opened this
/// connection, and the open-decision travels in the rendered payload; without
/// the initial send a needed installation would go unmentioned until something
/// happened to change it.
fn install_dialog_stream(
    app: Arc<CompanionApp>,
) -> impl tokio_stream::Stream<Item = Result<Event, Infallible>> {
    futures_util::stream::unfold(
        (app.subscribe_install_dialog(), app, true),
        |(mut receiver, app, initial)| async move {
            let status = match initial {
                true => app.install_status(),
                false => loop {
                    match receiver.recv().await {
                        Ok(InstallDialogEvent::Status(status)) => break *status,
                        Err(RecvError::Lagged(_)) => continue,
                        Err(RecvError::Closed) => return None,
                    }
                },
            };
            let html = match templates::InstallViews::new(&status).and_then(|views| views.dialog) {
                Some(dialog) => templates::render_install_dialog(&dialog),
                None => Ok(String::new()),
            };
            let html = html.unwrap_or_else(|error| {
                eprintln!("Could not render install dialog: {error}");
                "<div class=\"install-dialog-body\"><h2 id=\"install-dialog-title\">Script installation</h2><p role=\"alert\">The script installation dialog could not be displayed. Refresh the page.</p><div class=\"install-dialog-actions\"><button type=\"button\" data-install-dialog-close>Close</button></div></div>".to_owned()
            });
            Some((
                Ok(Event::default().event("install-dialog").data(html)),
                (receiver, app, false),
            ))
        },
    )
}

async fn install_accept(
    State(app): State<Arc<CompanionApp>>,
    headers: HeaderMap,
    Form(form): Form<InstallAcceptForm>,
) -> Response {
    if let Err(status) = validate_local_origin(&headers) {
        return (status, "Request origin not allowed.").into_response();
    }
    let request = match InstallAction::parse(&form.action) {
        Some(_) => InstallRequest::Accept {
            overwrite_confirmed: form.confirm.is_some(),
        },
        None => return (StatusCode::BAD_REQUEST, "Unknown install action.").into_response(),
    };
    match app.request_install(request) {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(error) => {
            app.notifier().notify(DisplayMessage::new(
                DisplayMessageKind::Warning,
                format!("Could not install scripts: {error}"),
            ));
            (StatusCode::CONFLICT, error).into_response()
        }
    }
}

/// Records that the user closed the prompt, so it is not brought forward again
/// during this connection. The condition is still reported in the header, and
/// Settings > "Check mod health…" asks for it again. AI processing remains
/// paused until the user resolves the condition or resumes it manually.
async fn install_dismiss(State(app): State<Arc<CompanionApp>>, headers: HeaderMap) -> Response {
    if let Err(status) = validate_local_origin(&headers) {
        return (status, "Request origin not allowed.").into_response();
    }
    match app.request_install(InstallRequest::Dismiss) {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(error) => {
            app.notifier().notify(DisplayMessage::new(
                DisplayMessageKind::Warning,
                format!("Could not dismiss the script installation prompt: {error}"),
            ));
            (StatusCode::CONFLICT, error).into_response()
        }
    }
}

/// Examines the installation again because the user asked, from the settings
/// menu, to be told about its health.
///
/// The answer arrives through the install dialog stream: the coordinator marks
/// the check as requested, and the next published snapshot opens the dialog
/// even when the state would not otherwise be worth interrupting for. A check
/// the user asked for is therefore always answered, including after an earlier
/// dismissal and including when everything is already up to date.
async fn install_check(State(app): State<Arc<CompanionApp>>, headers: HeaderMap) -> Response {
    if let Err(status) = validate_local_origin(&headers) {
        return (status, "Request origin not allowed.").into_response();
    }
    match app.request_install(InstallRequest::UserCheck) {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(error) => {
            app.notifier().notify(DisplayMessage::new(
                DisplayMessageKind::Warning,
                format!("Could not check the script installation: {error}"),
            ));
            (StatusCode::CONFLICT, error).into_response()
        }
    }
}

/// Sends the informational disabled-budget warning once per condition change.
/// A startup warning without a connected page stays pending until the first
/// connection, but a later browser refresh or reconnect does not replay it.
fn budget_warning_stream(
    app: Arc<CompanionApp>,
) -> impl tokio_stream::Stream<Item = Result<Event, Infallible>> {
    let receiver = app.subscribe_budget_warning();
    futures_util::stream::unfold((app, receiver), |(app, mut receiver)| async move {
        let pending = app.take_pending_budget_warning();
        if !pending {
            loop {
                match receiver.recv().await {
                    Ok(()) => break,
                    Err(RecvError::Lagged(_)) => continue,
                    Err(RecvError::Closed) => return None,
                }
            }
        }
        let html = templates::render_budget_warning().unwrap_or_else(|error| {
            eprintln!("Could not render budget warning: {error}");
            String::new()
        });
        Some((
            Ok(Event::default().event("budget-warning").data(html)),
            (app, receiver),
        ))
    })
}

/// Streams the current game lifecycle state and subsequent changes as
/// server-rendered HTML.
///
/// The installation status is watched as well as the lifecycle: until the
/// DFCompanion scripts are confirmed usable, the header names the mod instead of
/// the game, and that decision lives in the installation status.
fn lifecycle_state_stream(
    app: Arc<CompanionApp>,
) -> impl tokio_stream::Stream<Item = Result<Event, Infallible>> {
    futures_util::stream::unfold(
        (
            app.subscribe_lifecycle(),
            app.subscribe_install_dialog(),
            app,
            true,
            false,
        ),
        |(mut receiver, mut installs, app, initial, mut install_closed)| async move {
            if !initial {
                loop {
                    let changed = tokio::select! {
                        result = receiver.changed() => result.is_ok(),
                        result = installs.recv(), if !install_closed => match result {
                            Ok(_) => true,
                            Err(RecvError::Lagged(_)) => continue,
                            Err(RecvError::Closed) => {
                                install_closed = true;
                                false
                            }
                        },
                    };
                    if !changed {
                        if install_closed {
                            continue;
                        }
                        return None;
                    }
                    break;
                }
            }
            let lifecycle = receiver.borrow_and_update().clone();
            let mod_pill = templates::mod_pill_label(&app.install_status());
            let html = templates::render_lifecycle_state_content(&lifecycle, mod_pill)
                .and_then(|status| {
                    let (personas, global_id) = app
                        .ai
                        .configurations
                        .list_personas()
                        .map_err(|error| RenderError::new(&error))?;
                    let selector = templates::render_persona_selector(
                        &personas,
                        global_id.as_deref(),
                        &lifecycle,
                        "",
                    )?;
                    Ok(format!("<div id=\"lifecycle-state\" hx-swap-oob=\"innerHTML\">{status}</div><div id=\"persona-selector\" hx-swap-oob=\"innerHTML\">{selector}</div>"))
                });
            let html = match html {
                Ok(html) => html,
                Err(error) => {
                    eprintln!("Could not render lifecycle state: {error}");
                    "<div id=\"lifecycle-state\" hx-swap-oob=\"innerHTML\">Game status is unavailable. Refresh the page.</div>".to_owned()
                }
            };
            Some((
                Ok(Event::default().data(html)),
                (receiver, installs, app, false, install_closed),
            ))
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

async fn validate_local_request(
    State(expected_host): State<String>,
    request: Request<Body>,
    next: Next,
) -> Response {
    let host = request
        .headers()
        .get(header::HOST)
        .and_then(|value| value.to_str().ok());
    if host != Some(expected_host.as_str()) {
        eprintln!("Host not allowed: {:?}", host);
        return (StatusCode::FORBIDDEN, "Host not allowed.").into_response();
    }

    let mut response = next.run(request).await;
    let headers = response.headers_mut();
    headers.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static(
            "default-src 'none'; img-src 'self'; script-src 'self'; style-src 'self'; connect-src 'self'; form-action 'self'; base-uri 'none'; frame-ancestors 'none'",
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

/// Requires an Origin header that matches the expected local origin.
/// Returns an error status code when the header is missing or does not match.
/// Should be used on POST, PUT, PATCH, and DELETE requests to ensure they originate from the local origin.
fn validate_local_origin(headers: &HeaderMap) -> Result<(), StatusCode> {
    let origin = headers
        .get(header::ORIGIN)
        .and_then(|value| value.to_str().ok())
        .ok_or(StatusCode::FORBIDDEN)?;

    let host = headers
        .get(header::HOST)
        .and_then(|value| value.to_str().ok())
        .ok_or(StatusCode::FORBIDDEN)?;
    if origin.strip_prefix("http://") != Some(host) {
        return Err(StatusCode::FORBIDDEN);
    }
    Ok(())
}

#[cfg(test)]
mod tests;
