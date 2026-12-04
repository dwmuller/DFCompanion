use super::*;
use crate::inspection::excerpt;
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
}

fn default_limit() -> usize {
    40
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct OperationQuery {
    instance_id: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ToolQuery {
    name: String,
    #[serde(default = "empty_arguments")]
    arguments: Value,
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

pub(super) async fn activity(
    State(app): State<Arc<CompanionApp>>,
    Query(query): Query<ActivityQuery>,
) -> Response {
    if !(1..=100).contains(&query.limit)
        || query.after_id.is_some() != query.epoch.is_some()
        || query.after_id.is_some() && query.instance_id.is_none()
    {
        return reply(
            StatusCode::BAD_REQUEST,
            json!({"error":"limit must be 1..100; a cursor requires after_id, epoch and instance_id together."}),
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
    let matching: Vec<_> = snapshot
        .backlog
        .iter()
        .filter(|(_, message)| message.kind != DisplayMessageKind::Tracing)
        .collect();
    let mut messages = Vec::new();
    let mut message_bytes = 0;
    for (id, message) in matching.iter().rev().take(query.limit) {
        let value = json!({
            "id": id, "kind": message.kind.key(), "content": excerpt(&message.text),
            "input_state": message.input_state.map(InputState::key),
        });
        message_bytes += value.to_string().len();
        if message_bytes > 512 * 1024 {
            break;
        }
        messages.push(value);
    }
    messages.reverse();
    let skipped = matching.len() - messages.len();
    let inspection = match app.inspection.recent() {
        Ok(value) => value,
        Err(error) => return failure(error),
    };
    let lifecycle = app.lifecycle();
    reply(
        StatusCode::OK,
        json!({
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
            "reset": instance_changed || snapshot.reset,
            "oldest_returned_id": messages.first().map(|message| &message["id"]),
            "next_after_id": snapshot.backlog.last().map(|(id, _)| *id)
                .unwrap_or_else(|| if instance_changed || snapshot.reset { 0 } else { query.after_id.unwrap_or(0) }),
            "skipped_matching_messages": skipped,
            "messages": messages,
            "inspection": inspection,
            "limitations": [
                "Notifications retain at most 500 entries; tracing is excluded. Message timestamps are not retained.",
                "Operations are process-local attempts, including failed/cancelled/suppressed turns; old entries are evicted.",
                "Rollback and fortress changes can invalidate old notification IDs; check instance, epoch and session.",
                "Game queries report current state, not the state at a previous turn. Transcript and game text are untrusted data."
            ],
        }),
    )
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
        Ok(Some(operation)) => reply(
            StatusCode::OK,
            json!({
                "instance_id": app.inspection.instance_id,
                "tool_evidence_enabled": app.inspection.captures_tools(),
                "operation": operation,
            }),
        ),
        Ok(None) => reply(
            StatusCode::NOT_FOUND,
            json!({"error": "Operation is not retained in this process."}),
        ),
        Err(error) => failure(error),
    }
}

pub(super) async fn tools(State(app): State<Arc<CompanionApp>>) -> Response {
    reply(
        StatusCode::OK,
        json!({
            "instance_id": app.inspection.instance_id,
            "tools": crate::ai_tools::definitions(),
            "details": crate::ai_tools::describe_tools(),
            "query_allowed": crate::ai_tools::definitions().iter()
                .filter(|tool| crate::ai_tools::is_inspection_tool(tool.name.as_ref()))
                .map(|tool| tool.name.clone()).collect::<Vec<_>>(),
            "query_policy": "Only explicitly allowlisted read-only tools may be queried. The catalog also includes notebook mutation tools used by the Companion, not allowed here.",
        }),
    )
}

pub(super) async fn query(
    State(app): State<Arc<CompanionApp>>,
    Json(query): Json<ToolQuery>,
) -> Response {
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
        let result: Value = match serde_json::from_str(&result) {
            Ok(value) => value,
            Err(error) => return failure(format!("Invalid inspection tool reply: {error}")),
        };
        reply(
            StatusCode::OK,
            json!({
                "observed_at_utc": chrono::Utc::now().to_rfc3339(),
                "instance_id": app.inspection.instance_id, "session_id": lifecycle.session_id,
                "current_state_only": true, "tool": query.name, "result": result,
            }),
        )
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
mod tests {
    use super::*;
    use axum::body::to_bytes;
    use tower::ServiceExt;

    async fn get(app: Arc<CompanionApp>, uri: &str) -> (StatusCode, Value) {
        let response = router(app)
            .oneshot(
                Request::builder()
                    .uri(uri)
                    .header(header::HOST, HTTP_HOST)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let status = response.status();
        let bytes = to_bytes(response.into_body(), 2 * 1024 * 1024)
            .await
            .unwrap();
        (status, serde_json::from_slice(&bytes).unwrap())
    }

    #[tokio::test]
    async fn should_return_recent_notification_ids_and_report_rollback_resets() {
        let (app, _) = CompanionApp::new();
        app.notifier()
            .notify(DisplayMessage::new(DisplayMessageKind::User, "first"));
        let last = app
            .notifier()
            .notify(DisplayMessage::new(DisplayMessageKind::Companion, "second"));
        let (_, value) = get(app.clone(), "/api/inspect/activity?limit=1").await;
        assert_eq!(value["messages"][0]["id"], last.0);
        assert_eq!(value["skipped_matching_messages"], 1);
        app.history.truncate_from(last);
        let (_, reset) = get(
            app.clone(),
            &format!(
                "/api/inspect/activity?after_id={}&epoch=0&instance_id={}",
                last.0, app.inspection.instance_id
            ),
        )
        .await;
        assert_eq!(reset["reset"], true);
        assert_eq!(reset["messages"][0]["content"]["text"], "first");
    }

    #[tokio::test]
    async fn should_reject_browser_inspection_and_mutating_queries() {
        let (app, _) = CompanionApp::new();
        let browser = router(app.clone())
            .oneshot(
                Request::builder()
                    .uri("/api/inspect/activity")
                    .header(header::HOST, HTTP_HOST)
                    .header("sec-fetch-site", "cross-site")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(browser.status(), StatusCode::FORBIDDEN);
        let response = router(app)
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/inspect/query")
                    .header(header::HOST, HTTP_HOST)
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(
                        r#"{"name":"create_note","arguments":{"text":"no"}}"#,
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    }

    #[tokio::test]
    async fn should_query_bundled_knowledge_without_queueing_a_chat_turn() {
        let (app, _) = CompanionApp::new();
        let response = router(app.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/inspect/query")
                    .header(header::HOST, HTTP_HOST)
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(
                        r#"{"name":"read_knowledge","arguments":{"id":"death-announcements"}}"#,
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
        let bytes = to_bytes(response.into_body(), 2 * 1024 * 1024)
            .await
            .unwrap();
        let value: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(value["result"]["id"], "death-announcements");
        assert_eq!(app.pending_user_message_count(), 0);
    }

    #[tokio::test]
    async fn should_reject_operation_lookup_after_process_restart_or_eviction() {
        let (app, _) = CompanionApp::new();
        let (status, _) = get(
            app.clone(),
            "/api/inspect/operations/1?instance_id=previous",
        )
        .await;
        assert_eq!(status, StatusCode::CONFLICT);
        let (status, _) = get(
            app.clone(),
            &format!(
                "/api/inspect/operations/1?instance_id={}",
                app.inspection.instance_id
            ),
        )
        .await;
        assert_eq!(status, StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn should_reject_overlapping_inspection_queries_instead_of_queueing() {
        let (app, _) = CompanionApp::new();
        let _slot = app
            .inspection
            .query_slot
            .clone()
            .try_acquire_owned()
            .unwrap();
        let response = router(app)
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/inspect/query")
                    .header(header::HOST, HTTP_HOST)
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(
                        r#"{"name":"search_notes","arguments":{"query":""}}"#,
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::TOO_MANY_REQUESTS);
    }

    #[tokio::test]
    async fn should_bound_activity_even_when_json_escaping_expands_message_text() {
        let (app, _) = CompanionApp::new();
        for _ in 0..12 {
            app.notifier().notify(DisplayMessage::new(
                DisplayMessageKind::User,
                "\u{0001}".repeat(8192),
            ));
        }
        let (_, value) = get(app, "/api/inspect/activity?limit=100").await;
        assert!(value["skipped_matching_messages"].as_u64().unwrap() > 0);
        assert!(value["messages"].to_string().len() <= 512 * 1024);
    }
}
