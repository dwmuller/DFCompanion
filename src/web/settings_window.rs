//! The separate Settings window: its page, the change stream that keeps it
//! current, and the conflict-checked save.

use std::{
    collections::{BTreeMap, HashMap},
    convert::Infallible,
    sync::Arc,
};

use axum::{
    extract::{Form, State},
    http::{header, HeaderMap, Method, Request, StatusCode},
    middleware::Next,
    response::{
        sse::{Event, KeepAlive},
        IntoResponse, Response, Sse,
    },
};
use serde::Serialize;

use super::{
    configuration_items, fragment_response, management, orient_after_model_change, templates,
    validate_local_origin, RenderError,
};
use crate::{
    ai_config::{GlobalSelections, DEFAULT_PERSONA_ID},
    app::CompanionApp,
    game_state::LifecycleState,
};

#[derive(Serialize)]
struct Choice {
    value: String,
    label: String,
}

/// One saved value. Checkboxes use "true" and "false".
#[derive(Serialize)]
struct Field {
    value: String,
    /// What can be chosen; empty for controls that are not lists.
    options: Vec<Choice>,
}

impl Field {
    fn plain(value: impl ToString) -> Self {
        Self {
            value: value.to_string(),
            options: Vec::new(),
        }
    }

    fn choice(value: String, options: impl Iterator<Item = (String, String)>) -> Self {
        Self {
            value,
            options: options
                .map(|(value, label)| Choice { value, label })
                .collect(),
        }
    }
}

/// Everything the Settings pages show apart from the collections, sent whole so
/// the page can compare it with the values the player started editing from.
#[derive(Serialize)]
struct Snapshot {
    theme: &'static str,
    /// The loaded fortress session, or empty.
    session: String,
    fortress: String,
    /// Why fortress settings cannot be edited now; empty when they can.
    fortress_unavailable: &'static str,
    fields: BTreeMap<&'static str, Field>,
    currency: String,
    expenditure: String,
    budget_error: String,
    /// What each collection page should be showing, by page name.
    lists: BTreeMap<&'static str, String>,
}

impl Snapshot {
    fn value(&self, name: &str) -> &str {
        self.fields
            .get(name)
            .map_or("", |field| field.value.as_str())
    }
}

const NO_FORTRESS: &str = "Fortress settings are available when a fortress and an updated plugin \
                           are loaded. They are saved with that fortress.";
const FORTRESS_FIELDS: [&str; 3] = ["persona", "event_turns", "periodic_turns"];
const GENERAL_FIELDS: [&str; 3] = ["currency", "default_persona", "model"];
const SPENDING_FIELDS: [&str; 3] = ["enforcement", "pause_game", "spending_limit"];

fn snapshot(app: &CompanionApp) -> Result<Snapshot, String> {
    let (configurations, active_id) =
        configuration_items(&app.ai.configurations).map_err(|error| error.to_string())?;
    let (personas, global_id) = app.ai.configurations.list_personas()?;
    let lifecycle = app.lifecycle();
    let session = (lifecycle.state == LifecycleState::MapLoaded)
        .then(|| lifecycle.session_id.clone())
        .flatten()
        .unwrap_or_default();
    let loaded = !session.is_empty();
    // Only an updated plugin reports check-in settings for the session.
    let checkin = app
        .subscribe_checkin_settings()
        .borrow()
        .clone()
        .filter(|settings| loaded && settings.session_id == session);
    let default_id = global_id.unwrap_or_else(|| DEFAULT_PERSONA_ID.to_owned());
    let persona_choices: Vec<_> = personas
        .iter()
        .map(|persona| (persona.id.clone(), persona.display_name().to_string()))
        .collect();
    let default_persona = persona_choices
        .iter()
        .find(|(id, _)| *id == default_id)
        .map_or("Unavailable", |(_, name)| name.as_str());
    let fortress_persona = lifecycle
        .fortress_persona_id
        .clone()
        .filter(|_| loaded)
        .unwrap_or_default();
    let missing_persona = (!fortress_persona.is_empty()
        && !persona_choices
            .iter()
            .any(|(id, _)| *id == fortress_persona))
    .then(|| {
        (
            fortress_persona.clone(),
            "Unavailable Persona (choose a replacement)".to_owned(),
        )
    });
    let currency = app.settings.currency_symbol()?;
    let budget = app.budget_status();

    let fields = BTreeMap::from([
        (
            "currency",
            Field::choice(
                currency.clone(),
                templates::currency_choices(&currency).into_iter(),
            ),
        ),
        (
            "model",
            Field::choice(
                active_id.unwrap_or_default(),
                std::iter::once((String::new(), "None".to_owned())).chain(
                    configurations
                        .iter()
                        .map(|item| (item.id.clone(), item.menu_label())),
                ),
            ),
        ),
        (
            "persona",
            Field::choice(
                fortress_persona,
                std::iter::once((
                    String::new(),
                    format!("Use default Persona ({default_persona})"),
                ))
                .chain(missing_persona)
                .chain(persona_choices.iter().cloned()),
            ),
        ),
        (
            "default_persona",
            Field::choice(default_id.clone(), persona_choices.iter().cloned()),
        ),
        (
            "event_turns",
            Field::plain(checkin.as_ref().is_some_and(|c| c.settings.event_turns)),
        ),
        (
            "periodic_turns",
            Field::plain(
                checkin
                    .as_ref()
                    .is_some_and(|c| c.settings.interval.is_some()),
            ),
        ),
        (
            "enforcement",
            Field::plain(app.settings.budget_enforcement_enabled()?),
        ),
        (
            "pause_game",
            Field::plain(app.settings.pause_game_on_budget_violation()?),
        ),
        (
            "spending_limit",
            Field::plain(crate::budget::format_amount(app.settings.spending_limit()?)),
        ),
    ]);

    Ok(Snapshot {
        theme: app.settings.theme()?.key(),
        fortress: lifecycle
            .fortress_name
            .clone()
            .filter(|_| loaded)
            .unwrap_or_default(),
        fortress_unavailable: if checkin.is_some() { "" } else { NO_FORTRESS },
        session,
        fields,
        currency,
        expenditure: crate::budget::format_amount(budget.expenditure),
        budget_error: budget.error.unwrap_or_default(),
        lists: management::revisions(app)?,
    })
}

pub(super) async fn page(State(app): State<Arc<CompanionApp>>) -> Response {
    let _ = app.ensure_budget_loaded().await;
    fragment_response(
        StatusCode::OK,
        app.settings
            .theme()
            .map_err(|error| RenderError::new(&error))
            .and_then(templates::render_settings_page),
        "settings page",
    )
}

/// Waits until something a page might show could have changed.
pub(super) struct Changes {
    ui: tokio::sync::watch::Receiver<u64>,
    lifecycle: tokio::sync::watch::Receiver<crate::game_state::LifecycleStatus>,
    checkin: tokio::sync::watch::Receiver<Option<crate::app::ActiveCheckinSettings>>,
    budget: tokio::sync::watch::Receiver<crate::budget::BudgetStatus>,
}

impl Changes {
    pub(super) fn subscribe(app: &CompanionApp) -> Self {
        Self {
            ui: app.subscribe_ui_changes(),
            lifecycle: app.subscribe_lifecycle(),
            checkin: app.subscribe_checkin_settings(),
            budget: app.subscribe_budget_status(),
        }
    }

    /// Returns false once the application can no longer report changes.
    pub(super) async fn next(&mut self) -> bool {
        tokio::select! {
            result = self.ui.changed() => result.is_ok(),
            result = self.lifecycle.changed() => result.is_ok(),
            result = self.checkin.changed() => result.is_ok(),
            result = self.budget.changed() => result.is_ok(),
        }
    }
}

/// Streams a `snapshot` event on connection and after every visible change.
pub(super) async fn events(
    State(app): State<Arc<CompanionApp>>,
) -> Sse<impl tokio_stream::Stream<Item = Result<Event, Infallible>>> {
    let mut shutdown = app.shutdown_requested();
    let changes = Changes::subscribe(&app);
    let stream = futures_util::stream::unfold(
        (app, changes, String::new()),
        |(app, mut changes, mut sent)| async move {
            loop {
                if !sent.is_empty() && !changes.next().await {
                    return None;
                }
                let json = match snapshot(&app)
                    .and_then(|value| serde_json::to_string(&value).map_err(|e| e.to_string()))
                {
                    Ok(json) => json,
                    Err(error) => {
                        tracing::warn!(%error, "Could not read settings for the Settings window");
                        if !changes.next().await {
                            return None;
                        }
                        continue;
                    }
                };
                if json != sent {
                    sent.clone_from(&json);
                    let event = Event::default().event("snapshot").data(json);
                    return Some((Ok(event), (app, changes, sent)));
                }
            }
        },
    );
    let stream = futures_util::StreamExt::take_until(stream, async move {
        let _ = shutdown.wait_for(|stop| *stop).await;
    });
    Sse::new(stream).keep_alive(KeepAlive::default())
}

#[derive(Serialize)]
struct SaveReply {
    error: String,
    snapshot: Option<Snapshot>,
}

fn reply(app: &CompanionApp, status: StatusCode, error: &str) -> Response {
    let body = SaveReply {
        error: error.to_owned(),
        snapshot: snapshot(app).ok(),
    };
    (
        status,
        [(header::CACHE_CONTROL, "no-store")],
        axum::Json(body),
    )
        .into_response()
}

/// Saves the edited fields, named as in the snapshot. Each comes with a
/// `<name>_base` holding the value it was edited from; if that is no longer the
/// saved value, nothing is written and the page is told why.
pub(super) async fn save(
    State(app): State<Arc<CompanionApp>>,
    headers: HeaderMap,
    Form(form): Form<HashMap<String, String>>,
) -> Response {
    if let Err(status) = validate_local_origin(&headers) {
        return reply(&app, status, "Request origin not allowed.");
    }
    if app.is_read_only() {
        return reply(
            &app,
            StatusCode::FORBIDDEN,
            "Settings cannot be changed in read-only mode.",
        );
    }
    let current = match snapshot(&app) {
        Ok(current) => current,
        Err(error) => return reply(&app, StatusCode::SERVICE_UNAVAILABLE, &error),
    };
    let edited = |names: &[&str]| names.iter().any(|name| form.contains_key(*name));
    if edited(&FORTRESS_FIELDS) && form.get("session") != Some(&current.session) {
        return reply(
            &app,
            StatusCode::CONFLICT,
            "The fortress changed, so its settings were not saved. Nothing was changed.",
        );
    }
    let changed_elsewhere = current.fields.iter().any(|(name, field)| {
        form.get(*name).is_some_and(|value| {
            *value != field.value && form.get(&format!("{name}_base")) != Some(&field.value)
        })
    });
    if changed_elsewhere {
        return reply(
            &app,
            StatusCode::CONFLICT,
            "A value changed elsewhere since you started editing. Nothing was saved.",
        );
    }
    let result = async {
        if edited(&GENERAL_FIELDS) {
            save_general(&app, &form, &current).await?;
        }
        if edited(&SPENDING_FIELDS) {
            save_spending(&app, &form, &current).await?;
        }
        if edited(&FORTRESS_FIELDS) {
            save_fortress(&app, &form, &current).await?;
        }
        Ok::<_, (StatusCode, String)>(())
    }
    .await;
    match result {
        Ok(()) => reply(&app, StatusCode::OK, ""),
        Err((status, error)) => reply(&app, status, &error),
    }
}

/// The submitted value, or the saved one for a field that was not edited.
fn chosen(form: &HashMap<String, String>, current: &Snapshot, name: &str) -> String {
    form.get(name)
        .cloned()
        .unwrap_or_else(|| current.value(name).to_owned())
}

async fn write_settings(
    app: &Arc<CompanionApp>,
    write: impl FnOnce(&CompanionApp) -> Result<(), String> + Send + 'static,
) -> Result<(), (StatusCode, String)> {
    let worker = app.clone();
    match tokio::task::spawn_blocking(move || write(&worker)).await {
        Ok(result) => result.map_err(|error| (StatusCode::BAD_REQUEST, error)),
        Err(error) => {
            tracing::error!(%error, "Settings save task failed");
            Err((
                StatusCode::INTERNAL_SERVER_ERROR,
                "Could not confirm the save. Check the values before trying again.".to_owned(),
            ))
        }
    }
}

async fn save_general(
    app: &Arc<CompanionApp>,
    form: &HashMap<String, String>,
    current: &Snapshot,
) -> Result<(), (StatusCode, String)> {
    let currency = crate::settings::normalize_currency_symbol(&chosen(form, current, "currency"))
        .map_err(|_| {
        (
            StatusCode::BAD_REQUEST,
            "Choose one of the listed currency symbols.".to_owned(),
        )
    })?;
    let model = chosen(form, current, "model");
    let persona = chosen(form, current, "default_persona");
    let model_changed = model != current.value("model");
    let selections_changed = model_changed || persona != current.value("default_persona");
    let model_selected = !model.is_empty();
    write_settings(app, move |app| {
        if selections_changed {
            app.ai
                .configurations
                .set_global_selections(GlobalSelections {
                    active_model: model_selected.then_some(model.as_str()),
                    default_persona: Some(&persona),
                })?;
        }
        app.settings
            .set_currency_symbol(&currency)
            .map_err(|error| {
                tracing::error!(%error, "Could not save currency symbol");
                "The currency could not be saved. Other changes on this page may have been."
                    .to_owned()
            })
    })
    .await?;
    if model_changed {
        let _ = app.ensure_budget_loaded().await;
        app.enforce_budget_policy();
        app.clear_resolved_budget_dialog();
        if model_selected {
            orient_after_model_change(app);
        }
    }
    Ok(())
}

async fn save_spending(
    app: &Arc<CompanionApp>,
    form: &HashMap<String, String>,
    current: &Snapshot,
) -> Result<(), (StatusCode, String)> {
    let limit = crate::budget::parse_spending_limit(&chosen(form, current, "spending_limit"))
        .map_err(|error| (StatusCode::BAD_REQUEST, error))?;
    let enforcement = chosen(form, current, "enforcement") == "true";
    let pause_game = chosen(form, current, "pause_game") == "true";
    write_settings(app, move |app| {
        app.settings.set_budget_enforcement_enabled(enforcement)?;
        app.settings.set_spending_limit(limit)?;
        app.settings.set_pause_game_on_budget_violation(pause_game)
    })
    .await?;
    app.evaluate_disabled_budget_warning();
    let _ = app.ensure_budget_loaded().await;
    app.refresh_budget_status();
    app.enforce_budget_policy();
    app.clear_resolved_budget_dialog();
    Ok(())
}

async fn save_fortress(
    app: &Arc<CompanionApp>,
    form: &HashMap<String, String>,
    current: &Snapshot,
) -> Result<(), (StatusCode, String)> {
    app.save_fortress_settings(
        &current.session,
        &chosen(form, current, "persona"),
        chosen(form, current, "event_turns") == "true",
        chosen(form, current, "periodic_turns") == "true",
    )
    .await
    .map_err(|error| {
        app.refresh_checkin_settings();
        tracing::warn!(%error, "Could not save all fortress settings");
        (
            StatusCode::CONFLICT,
            format!("Some fortress settings may not have been saved; check the values. {error}"),
        )
    })
}

/// Resets the cumulative expenditure at once, without waiting for Apply.
pub(super) async fn reset_expenditure(
    State(app): State<Arc<CompanionApp>>,
    headers: HeaderMap,
) -> Response {
    if let Err(status) = validate_local_origin(&headers) {
        return reply(&app, status, "Request origin not allowed.");
    }
    match super::reset_expenditure(&app).await {
        Ok(()) => {
            app.clear_resolved_budget_dialog();
            reply(&app, StatusCode::OK, "")
        }
        Err((status, error)) => reply(&app, status, &error),
    }
}

/// Tells open pages to re-read what they show after any request that can save.
pub(super) async fn announce_changes(
    State(app): State<Arc<CompanionApp>>,
    request: Request<axum::body::Body>,
    next: Next,
) -> Response {
    let path = request.uri().path();
    let may_save = !matches!(*request.method(), Method::GET | Method::HEAD)
        && !path.starts_with("/chat")
        && !path.starts_with("/api/inspect");
    let response = next.run(request).await;
    if may_save {
        app.mark_ui_changed();
    }
    response
}
