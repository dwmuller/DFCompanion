//! The separate Settings window: its page, the change stream that keeps it
//! current, and the conflict-checked save.

use std::{convert::Infallible, sync::Arc};

use axum::{
    extract::{Form, State},
    http::{header, HeaderMap, Method, Request, StatusCode},
    middleware::Next,
    response::{
        sse::{Event, KeepAlive},
        IntoResponse, Response, Sse,
    },
};
use serde::{Deserialize, Serialize};

use super::{
    apply_active_model, apply_fortress_persona, configuration_items, fragment_response, templates,
    validate_local_origin, RenderError,
};
use crate::{app::CompanionApp, game_state::LifecycleState};

#[derive(Serialize)]
struct Choice {
    value: String,
    label: String,
}

#[derive(Serialize)]
struct Field {
    value: String,
    options: Vec<Choice>,
    /// Why the field cannot be edited now; empty when it can.
    unavailable: &'static str,
}

/// Everything the Settings page shows, sent whole so the page can compare it
/// with the values the player started editing from.
#[derive(Serialize)]
struct Snapshot {
    theme: &'static str,
    /// The loaded fortress session, or empty.
    session: String,
    fortress: String,
    model: Field,
    persona: Field,
    default_persona: String,
    currency: String,
    enforcement: bool,
    spending_limit: f64,
    expenditure: f64,
}

const NO_FORTRESS: &str = "Fortress settings are available when a fortress and an updated plugin \
                           are loaded. They are saved with that fortress.";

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
    let default_id = global_id
        .as_deref()
        .unwrap_or(crate::ai_config::DEFAULT_PERSONA_ID);
    let default_persona = personas
        .iter()
        .find(|persona| persona.id == default_id)
        .map_or_else(
            || "Unavailable".to_owned(),
            |persona| persona.display_name().to_string(),
        );

    let model_options = std::iter::once(Choice {
        value: String::new(),
        label: "None selected".to_owned(),
    })
    .chain(configurations.iter().map(|item| Choice {
        value: item.id.clone(),
        label: item.name().to_owned(),
    }))
    .collect();
    let persona_options = std::iter::once(Choice {
        value: String::new(),
        label: format!("Use default Persona ({default_persona})"),
    })
    .chain(personas.iter().map(|persona| Choice {
        value: persona.id.clone(),
        label: persona.display_name().to_string(),
    }))
    .collect();

    Ok(Snapshot {
        theme: app.settings.theme()?.key(),
        fortress: lifecycle
            .fortress_name
            .clone()
            .filter(|_| loaded)
            .unwrap_or_default(),
        model: Field {
            value: active_id.unwrap_or_default(),
            options: model_options,
            unavailable: "",
        },
        persona: Field {
            value: lifecycle
                .fortress_persona_id
                .clone()
                .filter(|_| loaded)
                .unwrap_or_default(),
            options: persona_options,
            unavailable: if loaded { "" } else { NO_FORTRESS },
        },
        session,
        default_persona,
        currency: app.settings.currency_symbol()?,
        enforcement: app.settings.budget_enforcement_enabled()?,
        spending_limit: app.settings.spending_limit()?,
        expenditure: app.budget_status().expenditure,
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
    budget: tokio::sync::watch::Receiver<crate::budget::BudgetStatus>,
}

impl Changes {
    pub(super) fn subscribe(app: &CompanionApp) -> Self {
        Self {
            ui: app.subscribe_ui_changes(),
            lifecycle: app.subscribe_lifecycle(),
            budget: app.subscribe_budget_status(),
        }
    }

    /// Returns false once the application can no longer report changes.
    pub(super) async fn next(&mut self) -> bool {
        tokio::select! {
            result = self.ui.changed() => result.is_ok(),
            result = self.lifecycle.changed() => result.is_ok(),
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

#[derive(Deserialize)]
pub(super) struct SaveForm {
    model: Option<String>,
    model_base: Option<String>,
    persona: Option<String>,
    persona_base: Option<String>,
    session: Option<String>,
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

/// Saves the edited fields. Each carries the value it was edited from; if that
/// is no longer the saved value, nothing is written and the page is told why.
pub(super) async fn save(
    State(app): State<Arc<CompanionApp>>,
    headers: HeaderMap,
    Form(form): Form<SaveForm>,
) -> Response {
    if let Err(status) = validate_local_origin(&headers) {
        return reply(&app, status, "Request origin not allowed.");
    }
    let current = match snapshot(&app) {
        Ok(current) => current,
        Err(error) => return reply(&app, StatusCode::SERVICE_UNAVAILABLE, &error),
    };
    let model = form.model.as_deref();
    let persona = form.persona.as_deref();
    if persona.is_some() && form.session.as_deref() != Some(current.session.as_str()) {
        return reply(
            &app,
            StatusCode::CONFLICT,
            "The fortress changed, so the fortress Persona was not saved. Nothing was changed.",
        );
    }
    let changed_elsewhere = |value: Option<&str>, base: Option<&str>, now: &str| {
        value.is_some_and(|value| base != Some(now) && value != now)
    };
    if changed_elsewhere(model, form.model_base.as_deref(), &current.model.value)
        || changed_elsewhere(
            persona,
            form.persona_base.as_deref(),
            &current.persona.value,
        )
    {
        return reply(
            &app,
            StatusCode::CONFLICT,
            "A value changed elsewhere since you started editing. Nothing was saved.",
        );
    }
    if let Some(model) = model {
        if let Err(error) = apply_active_model(&app, model).await {
            return reply(&app, StatusCode::BAD_REQUEST, &error);
        }
    }
    if let Some(persona) = persona {
        if let Err((status, error)) = apply_fortress_persona(&app, persona, &current.session).await
        {
            let error = if model.is_some() {
                format!("The model was saved, but the fortress Persona was not: {error}")
            } else {
                error
            };
            return reply(&app, status, &error);
        }
    }
    reply(&app, StatusCode::OK, "")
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
        && !path.starts_with("/api/inspection");
    let response = next.run(request).await;
    if may_save {
        app.mark_ui_changed();
    }
    response
}
