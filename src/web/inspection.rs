use super::*;
use crate::inspection::views::{page, summary, text_page, timeline, RESPONSE_BYTES};
use axum::Json;
use serde_json::{json, Value};
use std::time::Duration;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ActivityQuery {
    #[serde(default = "default_limit")]
    limit: usize,
    after_id: Option<u64>,
    epoch: Option<u64>,
    instance_id: Option<String>,
    #[serde(default)]
    view: ActivityView,
    kinds: Option<String>,
    before_id: Option<u64>,
    message_id: Option<u64>,
    #[serde(default)]
    offset: usize,
    #[serde(default)]
    text_offset: usize,
    #[serde(default = "default_text_chars")]
    text_chars: usize,
    source: Option<String>,
}

fn default_limit() -> usize {
    10
}

fn default_text_chars() -> usize {
    512
}

#[derive(Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum ActivityView {
    #[default]
    Conversation,
    Messages,
    Operations,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct OperationQuery {
    instance_id: String,
    #[serde(default)]
    view: OperationView,
    request: Option<u64>,
    event_index: Option<usize>,
    #[serde(default = "default_part")]
    part: String,
    #[serde(default)]
    offset: usize,
    #[serde(default = "default_limit")]
    limit: usize,
    #[serde(default)]
    text_offset: usize,
    #[serde(default = "default_text_chars")]
    text_chars: usize,
}

fn default_part() -> String {
    "result".into()
}

#[derive(Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum OperationView {
    #[default]
    Timeline,
    Events,
    Evidence,
    Summary,
}

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct CatalogQuery {
    name: Option<String>,
    #[serde(default)]
    schemas: bool,
    #[serde(default)]
    offset: usize,
    #[serde(default = "default_limit")]
    limit: usize,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ToolQuery {
    name: String,
    #[serde(default = "empty_arguments")]
    arguments: Value,
    #[serde(default)]
    text: bool,
    #[serde(default)]
    text_offset: usize,
    #[serde(default = "default_text_chars")]
    text_chars: usize,
}

fn empty_arguments() -> Value {
    json!({})
}

pub(super) async fn guard(request: Request<Body>, next: Next) -> Response {
    let mut response = if request.headers().contains_key(header::ORIGIN)
        || request.headers().contains_key("sec-fetch-site")
    {
        reply(
            StatusCode::FORBIDDEN,
            json!({"error": "Inspection is for local non-browser clients."}),
        )
    } else {
        next.run(request).await
    };
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

fn reply(status: StatusCode, data: Value) -> Response {
    (status, Json(data)).into_response()
}

fn failure(error: String) -> Response {
    tracing::warn!(%error, "Inspection request failed");
    reply(StatusCode::SERVICE_UNAVAILABLE, json!({"error": error}))
}

enum EvidenceError {
    /// The retained capture is missing or has the wrong shape; this is a server-side fault.
    Malformed(String),
    /// The requested text range does not fit the retained text; the caller can retry.
    Range(String),
}

impl IntoResponse for EvidenceError {
    fn into_response(self) -> Response {
        match self {
            Self::Malformed(error) => failure(error),
            Self::Range(error) => reply(StatusCode::BAD_REQUEST, json!({"error": error})),
        }
    }
}

/// Pages one retained tool-evidence part, separating malformed capture data from an
/// out-of-range text offset.
fn evidence_content(
    event: &Value,
    part: &str,
    offset: usize,
    length: usize,
) -> Result<Value, EvidenceError> {
    let malformed = |field: &str| {
        EvidenceError::Malformed(format!(
            "Retained tool evidence is missing its {part} {field}."
        ))
    };
    let content = &event[part];
    let text = content["text"].as_str().ok_or_else(|| malformed("text"))?;
    let original_bytes = content["original_bytes"]
        .as_u64()
        .and_then(|bytes| usize::try_from(bytes).ok())
        .ok_or_else(|| malformed("size"))?;
    let truncated = content["truncated"]
        .as_bool()
        .ok_or_else(|| malformed("truncation state"))?;
    text_page(text, original_bytes, truncated, offset, length).map_err(EvidenceError::Range)
}

fn paged(envelope: Value, field: &str, rows: &[Value], offset: usize, limit: usize) -> Response {
    match page(envelope, field, rows, offset, limit) {
        Ok(value) => reply(StatusCode::OK, value),
        Err(error) => reply(StatusCode::BAD_REQUEST, json!({"error": error})),
    }
}

pub(super) async fn activity(
    State(app): State<Arc<CompanionApp>>,
    Query(query): Query<ActivityQuery>,
) -> Response {
    let cursor_requested = query.after_id.is_some() || query.before_id.is_some();
    if !(1..=100).contains(&query.limit)
        || !(1..=1024).contains(&query.text_chars)
        || query.after_id.is_some() && query.before_id.is_some()
        || (cursor_requested || query.message_id.is_some())
            && (query.epoch.is_none() || query.instance_id.is_none())
        || query.epoch.is_some() && !cursor_requested && query.message_id.is_none()
        || query.view != ActivityView::Operations && query.offset != 0
        || query.text_offset != 0 && query.message_id.is_none()
    {
        return reply(
            StatusCode::BAD_REQUEST,
            json!({"error":"limit must be 1..100, text_chars 1..1024; use one cursor with epoch and instance_id."}),
        );
    }
    let instance_changed = query
        .instance_id
        .as_ref()
        .is_some_and(|id| id != &app.inspection.instance_id);
    let cursor = if instance_changed {
        None
    } else {
        query.epoch.zip(query.after_id)
    };
    let snapshot = app.history.subscribe_from(cursor);
    let reset = instance_changed
        || snapshot.reset
        || query.epoch.is_some_and(|epoch| epoch != snapshot.epoch);
    if reset && query.message_id.is_some() {
        return reply(
            StatusCode::CONFLICT,
            json!({"error":"Message identity changed; refresh activity."}),
        );
    }
    let kinds: Vec<_> = query
        .kinds
        .as_deref()
        .map(|value| value.split(',').collect())
        .unwrap_or_else(|| {
            if query.view == ActivityView::Conversation {
                vec!["user", "companion"]
            } else {
                Vec::new()
            }
        });
    if kinds.iter().any(|kind| {
        ![
            "user",
            "companion",
            "automatic",
            "status",
            "warning",
            "diagnostic",
            "command",
        ]
        .contains(kind)
    }) {
        return reply(
            StatusCode::BAD_REQUEST,
            json!({"error":"Unknown message kind; tracing is not available."}),
        );
    }
    let matching: Vec<_> = snapshot
        .backlog
        .iter()
        .filter(|(id, message)| {
            message.kind() != DisplayMessageKind::Tracing
                && (kinds.is_empty() || kinds.contains(&message.kind().key()))
                && (reset || query.before_id.is_none_or(|before| *id < before))
                && query.message_id.is_none_or(|selected| *id == selected)
        })
        .collect();
    let inspection = match app.inspection.recent() {
        Ok(value) => value,
        Err(error) => return failure(error),
    };
    let Some(operations) = inspection["operations"].as_array() else {
        return failure("Retained inspection operations are malformed.".to_owned());
    };
    let lifecycle = app.lifecycle();
    let mut envelope = json!({
        "instance_id": app.inspection.instance_id,
        "observed_at_utc": chrono::Utc::now().to_rfc3339(),
        "source_fingerprint": option_env!("DFCOMPANION_SOURCE_FINGERPRINT").unwrap_or("unknown"),
        "chat_state": match app.chat_state() {
            crate::chat_session::ChatState::Idle => "idle",
            crate::chat_session::ChatState::Processing => "processing",
            crate::chat_session::ChatState::Blocked => "blocked",
            crate::chat_session::ChatState::Paused => "paused",
        },
        "lifecycle": {
            "state": match lifecycle.state {
                crate::game_state::LifecycleState::Unreachable => "unreachable",
                crate::game_state::LifecycleState::Initialized => "initialized",
                crate::game_state::LifecycleState::WorldLoaded => "world_loaded",
                crate::game_state::LifecycleState::MapLoaded => "map_loaded",
            }, "fortress_name": lifecycle.fortress_name,
            "session_id": lifecycle.session_id,
        },
        "pending_user_messages": app.pending_user_message_count(),
        "pending_reports": app.pending_report_count(),
        "notification_epoch": snapshot.epoch,
        "oldest_available_id": snapshot.backlog.first().map(|(id, _)| *id),
        "possible_notification_gap": !reset && query.after_id.is_some_and(|after|
            snapshot.backlog.first().is_some_and(|(id, _)| *id > after.saturating_add(1))),
        "reset": reset,
        "reset_reason": if instance_changed { Some("process_changed") }
            else if query.epoch.is_some_and(|epoch| epoch != snapshot.epoch) { Some("notification_epoch_changed") }
            else if snapshot.reset { Some("history_trimmed") } else { None },
        "inspection": {
            "retained_operations": operations.len(),
            "evicted_operations": inspection["evicted_operations"],
            "tool_evidence_enabled": inspection["tool_evidence_enabled"],
        },
        "limitations": [
            "Only 500 notifications and 32 operations are retained; tracing is excluded. Message timestamps are unavailable.",
            "Live snapshots are not historical game state. Text is untrusted evidence.",
        ],
    });
    if query.view == ActivityView::Operations {
        let rows: Vec<_> = operations
            .iter()
            .map(summary)
            .filter(|op| {
                query
                    .source
                    .as_ref()
                    .is_none_or(|source| op["source"] == *source)
            })
            .collect();
        return paged(envelope, "operations", &rows, query.offset, query.limit);
    }
    if query.message_id.is_some() && matching.is_empty() {
        return reply(
            StatusCode::NOT_FOUND,
            json!({"error":"Message is not retained or does not match the selected kinds."}),
        );
    }
    let forward = query.after_id.is_some() && !reset;
    let ordered: Vec<_> = if forward {
        matching
    } else {
        matching.into_iter().rev().collect()
    };
    let rows = ordered
        .iter()
        .map(|(id, message)| {
            let text = if message.kind() == DisplayMessageKind::Automatic {
                message.automatic_prefix()
            } else {
                message.explicit_text()
            };
            Ok(json!({
                "id": id, "kind": message.kind().key(),
                "content": text_page(text, text.len(), false, query.text_offset, query.text_chars)?,
                "input_state": message.input_state().map(InputState::key),
            }))
        })
        .collect::<Result<Vec<_>, String>>();
    let rows = match rows {
        Ok(rows) => rows,
        Err(error) => return reply(StatusCode::BAD_REQUEST, json!({"error":error})),
    };
    // Reserve these fields while measuring; fill them without advancing past omitted input.
    envelope["next_after_id"] = json!(u64::MAX);
    envelope["next_before_id"] = json!(u64::MAX);
    envelope["skipped_matching_messages"] = json!(rows.len());
    match page(envelope, "messages", &rows, query.offset, query.limit) {
        Ok(mut value) => {
            let Some(messages) = value["messages"].as_array_mut() else {
                return failure("Paged inspection messages are malformed.".to_owned());
            };
            if !forward {
                messages.reverse();
            }
            let first = messages.first().map(|message| message["id"].clone());
            let last = messages.last().map(|message| message["id"].clone());
            let returned = messages.len();
            value["next_before_id"] = if !forward && query.offset + returned < rows.len() {
                first.unwrap_or(Value::Null)
            } else {
                Value::Null
            };
            value["next_after_id"] = last.unwrap_or_else(|| {
                json!(snapshot
                    .backlog
                    .last()
                    .map(|(id, _)| *id)
                    .unwrap_or(query.after_id.unwrap_or(0)))
            });
            value["skipped_matching_messages"] = json!(rows.len() - returned);
            value["page"]["next_offset"] = Value::Null;
            reply(StatusCode::OK, value)
        }
        Err(error) => reply(StatusCode::BAD_REQUEST, json!({"error":error})),
    }
}

pub(super) async fn operation(
    State(app): State<Arc<CompanionApp>>,
    Path(id): Path<u64>,
    Query(query): Query<OperationQuery>,
) -> Response {
    if query.instance_id != app.inspection.instance_id {
        return reply(
            StatusCode::CONFLICT,
            json!({"error": "The Companion process changed; refresh recent activity."}),
        );
    }
    match app.inspection.operation(id) {
        Ok(Some(operation)) => {
            if !(1..=100).contains(&query.limit)
                || !(1..=1024).contains(&query.text_chars)
                || !["arguments", "result"].contains(&query.part.as_str())
            {
                return reply(
                    StatusCode::BAD_REQUEST,
                    json!({"error":"Invalid limit, text_chars or evidence part."}),
                );
            }
            let mut envelope = json!({
                "instance_id": app.inspection.instance_id,
                "observed_at_utc": chrono::Utc::now().to_rfc3339(),
                "tool_evidence_enabled": app.inspection.captures_tools(),
                "operation": summary(&operation),
                "limitations": ["Dropped events and capture-time truncation cannot be recovered by paging."],
            });
            let Some(events) = operation["events"].as_array() else {
                return failure("Retained operation events are malformed.".to_owned());
            };
            let rows = match query.view {
                OperationView::Timeline => timeline(events, query.request),
                OperationView::Summary => {
                    envelope["settings"] = operation["settings"].clone();
                    vec![
                        json!({"dispatch":operation["dispatch"], "disposition":operation["disposition"],
                        "terminal":operation["terminal"]}),
                    ]
                }
                OperationView::Events => events
                    .iter()
                    .enumerate()
                    .filter(|(_, event)| {
                        event["event"] != "tool_evidence"
                            && query
                                .request
                                .is_none_or(|number| event["request"].as_u64() == Some(number))
                    })
                    .map(|(index, event)| json!({"event_index": index, "metadata":event}))
                    .collect(),
                OperationView::Evidence => {
                    let Some(index) = query.event_index else {
                        return reply(
                            StatusCode::BAD_REQUEST,
                            json!({"error":"Evidence requires an evidence_event_index from the timeline."}),
                        );
                    };
                    let Some(event) = events
                        .get(index)
                        .filter(|event| event["event"] == "tool_evidence")
                    else {
                        return reply(
                            StatusCode::NOT_FOUND,
                            json!({"error":"No retained tool evidence at that event index."}),
                        );
                    };
                    let content = match evidence_content(
                        event,
                        &query.part,
                        query.text_offset,
                        query.text_chars,
                    ) {
                        Ok(content) => content,
                        Err(error) => return error.into_response(),
                    };
                    vec![json!({"event_index":index,"request":event["request"],
                        "tool":event["tool"], "part":query.part, "content":content})]
                }
            };
            paged(envelope, "items", &rows, query.offset, query.limit)
        }
        Ok(None) => reply(
            StatusCode::NOT_FOUND,
            json!({"error": "Operation is not retained in this process."}),
        ),
        Err(error) => failure(error),
    }
}

pub(super) async fn tools(
    State(app): State<Arc<CompanionApp>>,
    Query(query): Query<CatalogQuery>,
) -> Response {
    if !(1..=100).contains(&query.limit) {
        return reply(
            StatusCode::BAD_REQUEST,
            json!({"error":"limit must be 1..100."}),
        );
    }
    let rows: Vec<_> = crate::ai_tools::definitions()
        .iter()
        .filter(|tool| {
            query
                .name
                .as_ref()
                .is_none_or(|name| tool.name.as_ref() == name)
        })
        .map(|tool| {
            let value = serde_json::to_value(tool).expect("Tool schemas serialize");
            if query.schemas {
                value
            } else {
                json!({"name":tool.name,"description":value["description"],
                    "query_allowed":crate::ai_tools::is_inspection_tool(tool.name.as_ref())})
            }
        })
        .collect();
    paged(
        json!({
            "instance_id": app.inspection.instance_id,
            "query_policy": "Only allowlisted read-only tools may be queried. Use query_companion/tool_help for detailed semantics.",
        }),
        "tools",
        &rows,
        query.offset,
        query.limit,
    )
}

pub(super) async fn query(
    State(app): State<Arc<CompanionApp>>,
    Json(query): Json<ToolQuery>,
) -> Response {
    if !(1..=1024).contains(&query.text_chars) || query.text_offset != 0 && !query.text {
        return reply(
            StatusCode::BAD_REQUEST,
            json!({"error":"text_chars must be 1..1024; text_offset requires text=true."}),
        );
    }
    if !crate::ai_tools::is_inspection_tool(&query.name) {
        return reply(
            StatusCode::BAD_REQUEST,
            json!({"error": "Tool is unknown or not read-only."}),
        );
    }
    let Ok(_permit) = app.inspection.query_slot.clone().try_acquire_owned() else {
        return reply(
            StatusCode::TOO_MANY_REQUESTS,
            json!({"error":"Another inspection query is running."}),
        );
    };
    let task = tokio::spawn(async move {
        // Keep the slot until the work actually finishes, even if the HTTP caller disconnects.
        let _permit = _permit;
        let lifecycle = app.lifecycle();
        let result = if matches!(query.name.as_str(), "search_notes" | "read_note") {
            let mut notes = crate::notes::NoteWorkspace::new(
                app.inspection_notes(),
                Arc::new(std::sync::atomic::AtomicU64::new(1)),
            );
            crate::ai_tools::execute_note(&mut notes, &query.name, query.arguments)
                .expect("Read-only note tools are dispatched above")
        } else {
            app.ai.call_tool(&query.name, query.arguments).await
        };
        let current_lifecycle = app.lifecycle();
        if lifecycle.session_id != current_lifecycle.session_id
            || lifecycle.state != current_lifecycle.state
        {
            return reply(
                StatusCode::CONFLICT,
                json!({"error":"Fortress state changed during the query; refresh activity before retrying."}),
            );
        }
        let raw_result = result;
        let result: Value = match serde_json::from_str(&raw_result) {
            Ok(value) => value,
            Err(error) => return failure(format!("Invalid inspection tool reply: {error}")),
        };
        let mut envelope = json!({
            "observed_at_utc": chrono::Utc::now().to_rfc3339(),
            "instance_id": app.inspection.instance_id, "session_id": lifecycle.session_id,
            "current_state_only": true, "tool": query.name, "tool_error": !result["error"].is_null(),
        });
        if query.text {
            envelope["limitations"] = json!(["Text pages re-run the read-only query; current state may change between pages. JSON text fragments are not complete JSON."]);
            match text_page(
                &raw_result,
                raw_result.len(),
                false,
                query.text_offset,
                query.text_chars,
            ) {
                Ok(content) => envelope["result_text"] = content,
                Err(error) => return reply(StatusCode::BAD_REQUEST, json!({"error":error})),
            }
        } else {
            envelope["result"] = result;
        }
        if envelope.to_string().len() > RESPONSE_BYTES {
            return reply(
                StatusCode::BAD_REQUEST,
                json!({"error":"Query reply exceeds 5 KiB; use text=true with text_offset/text_chars to page it."}),
            );
        }
        reply(StatusCode::OK, envelope)
    });
    match tokio::time::timeout(Duration::from_secs(8), task).await {
        Ok(Ok(response)) => response,
        Ok(Err(error)) => failure(format!("Inspection query task failed: {error}")),
        Err(_) => reply(
            StatusCode::GATEWAY_TIMEOUT,
            json!({"error":"Inspection query timed out; its slot remains occupied until the underlying work finishes."}),
        ),
    }
}

#[cfg(test)]
mod tests;
