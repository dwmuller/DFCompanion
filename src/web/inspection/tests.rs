use super::*;
use axum::body::to_bytes;
use tower::ServiceExt;

fn router(app: Arc<CompanionApp>) -> Router {
    crate::web::router(app, 3000)
}

async fn send(app: Arc<CompanionApp>, uri: &str, body: Option<Value>) -> (StatusCode, Value) {
    let request = Request::builder()
        .method(if body.is_some() { "POST" } else { "GET" })
        .uri(uri)
        .header(header::HOST, HTTP_HOST)
        .header(header::CONTENT_TYPE, "application/json")
        .body(body.map_or_else(Body::empty, |value| Body::from(value.to_string())))
        .unwrap();
    let response = router(app).oneshot(request).await.unwrap();
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    let status = response.status();
    let bytes = to_bytes(response.into_body(), 2 * 1024 * 1024)
        .await
        .unwrap();
    (status, serde_json::from_slice(&bytes).unwrap())
}

async fn get(app: Arc<CompanionApp>, uri: &str) -> (StatusCode, Value) {
    send(app, uri, None).await
}

#[tokio::test]
async fn should_return_recent_notification_ids_and_report_rollback_resets() {
    let app = crate::app::tests::new_for_test();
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
            last.0, app.inspection.instance_id,
        ),
    )
    .await;
    assert_eq!(reset["reset"], true);
    assert_eq!(reset["reset_reason"], "notification_epoch_changed");
    assert_eq!(reset["messages"][0]["content"]["text"], "first");
}

#[tokio::test]
async fn should_return_only_explicit_text_for_inspected_messages() {
    let app = crate::app::tests::new_for_test();
    app.notifier().notify(
        DisplayMessage::new(DisplayMessageKind::User, "secretprefixvisible")
            .with_automatic_prefix_len("secretprefix".len()),
    );
    let (_, value) = get(app.clone(), "/api/inspect/activity").await;
    assert_eq!(value["messages"][0]["content"]["text"], "visible");
}

#[tokio::test]
async fn should_return_automatic_prompt_text_for_automatic_cards() {
    let app = crate::app::tests::new_for_test();
    app.notifier()
        .notify(DisplayMessage::automatic_prompt("No player message."));
    let (_, value) = get(app.clone(), "/api/inspect/activity?kinds=automatic").await;
    assert_eq!(value["messages"][0]["kind"], "automatic");
    assert_eq!(
        value["messages"][0]["content"]["text"],
        "No player message."
    );
}

#[tokio::test]
async fn should_reject_browser_inspection_and_mutating_queries() {
    let app = crate::app::tests::new_for_test();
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
    let (status, _) = send(
        app,
        "/api/inspect/query",
        Some(json!({
            "name":"create_note","arguments":{"text":"no"}
        })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn should_query_bundled_knowledge_without_queueing_a_chat_turn() {
    let app = crate::app::tests::new_for_test();
    let (status, value) = send(
        app.clone(),
        "/api/inspect/query",
        Some(json!({
            "name":"read_knowledge", "arguments":{"id":"death-announcements"}
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(value["result"]["id"], "death-announcements");
    assert_eq!(app.pending_user_message_count(), 0);
}

#[tokio::test]
async fn should_reject_operation_lookup_after_process_restart_or_eviction() {
    let app = crate::app::tests::new_for_test();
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
            app.inspection.instance_id,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn should_reject_overlapping_inspection_queries_instead_of_queueing() {
    let app = crate::app::tests::new_for_test();
    let _slot = app
        .inspection
        .query_slot
        .clone()
        .try_acquire_owned()
        .unwrap();
    let (status, _) = send(
        app,
        "/api/inspect/query",
        Some(json!({
            "name":"search_notes", "arguments":{"query":""}
        })),
    )
    .await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS);
}

#[tokio::test]
async fn should_page_forward_without_skipping_filtered_or_budget_limited_messages() {
    let app = crate::app::tests::new_for_test();
    let baseline = app
        .notifier()
        .notify(DisplayMessage::new(DisplayMessageKind::Status, "baseline"));
    let mut expected = Vec::new();
    for _ in 0..12 {
        expected.push(
            app.notifier()
                .notify(DisplayMessage::new(
                    DisplayMessageKind::User,
                    "\u{0001}".repeat(8192),
                ))
                .0,
        );
        app.notifier().notify(DisplayMessage::new(
            DisplayMessageKind::Status,
            "not conversation",
        ));
    }
    let mut after = baseline.0;
    let mut returned = Vec::new();
    for _ in 0..20 {
        let (status, value) = get(
            app.clone(),
            &format!(
                "/api/inspect/activity?after_id={after}&epoch=0&instance_id={}&limit=100",
                app.inspection.instance_id,
            ),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert!(value.to_string().len() <= RESPONSE_BYTES);
        let messages = value["messages"].as_array().unwrap();
        if messages.is_empty() {
            break;
        }
        returned.extend(
            messages
                .iter()
                .map(|message| message["id"].as_u64().unwrap()),
        );
        after = value["next_after_id"].as_u64().unwrap();
    }
    assert_eq!(returned, expected);
}

#[tokio::test]
async fn should_backfill_before_the_first_returned_message() {
    let app = crate::app::tests::new_for_test();
    let first = app
        .notifier()
        .notify(DisplayMessage::new(DisplayMessageKind::User, "first"));
    app.notifier()
        .notify(DisplayMessage::new(DisplayMessageKind::Status, "noise"));
    app.notifier()
        .notify(DisplayMessage::new(DisplayMessageKind::Companion, "last"));
    let (_, latest) = get(app.clone(), "/api/inspect/activity?limit=1").await;
    let (status, older) = get(
        app.clone(),
        &format!(
            "/api/inspect/activity?before_id={}&epoch=0&instance_id={}",
            latest["next_before_id"], app.inspection.instance_id,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(older["messages"][0]["id"], first.0);
    assert_eq!(older["messages"].as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn should_read_selected_message_text_beyond_the_old_excerpt_limit() {
    let app = crate::app::tests::new_for_test();
    let id = app.notifier().notify(DisplayMessage::new(
        DisplayMessageKind::User,
        "\u{20ac}".repeat(9000),
    ));
    let (status, value) = get(
        app.clone(),
        &format!(
        "/api/inspect/activity?message_id={}&epoch=0&instance_id={}&text_offset=8990&text_chars=20",
        id.0, app.inspection.instance_id,
    ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let content = &value["messages"][0]["content"];
    assert_eq!(content["text"], "\u{20ac}".repeat(10));
    assert_eq!(content["original_bytes"], 27000);
    assert_eq!(content["capture_truncated"], false);
    assert!(content["next_offset"].is_null());
}

#[tokio::test]
async fn should_identify_repeated_tool_calls_and_page_only_retained_evidence() {
    use crate::inspection::{record_metadata, record_tool};
    let app = crate::app::tests::new_for_test();
    app.inspection.enable_tool_capture();
    app.inspection
        .scope(async {
            record_metadata(&mut json!({"event":"operation_started", "operation_id":1}));
            for _ in 0..2 {
                record_metadata(&mut json!({"event":"tool_finished", "operation_id":1,
                "request":1, "tool":"read_note", "executed":true}));
                record_tool(
                    Some(1),
                    1,
                    "read_note",
                    &json!({}),
                    &"\u{20ac}".repeat(9000),
                );
            }
        })
        .await;
    let uri = format!(
        "/api/inspect/operations/1?instance_id={}",
        app.inspection.instance_id
    );
    let (status, value) = get(app.clone(), &uri).await;
    assert_eq!(status, StatusCode::OK);
    let calls = value["items"].as_array().unwrap();
    assert_eq!(calls.len(), 2);
    assert_ne!(
        calls[0]["evidence_event_index"],
        calls[1]["evidence_event_index"]
    );
    assert!(!value.to_string().contains('\u{20ac}'));
    let (status, evidence) = get(
        app,
        &format!(
            "{uri}&view=evidence&event_index={}&text_offset=2700&text_chars=100",
            calls[0]["evidence_event_index"],
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let content = &evidence["items"][0]["content"];
    assert_eq!(content["text"], "\u{20ac}".repeat(30));
    assert_eq!(content["retained_bytes"], 8190);
    assert_eq!(content["original_bytes"], 27000);
    assert_eq!(content["capture_truncated"], true);
    assert!(content["next_offset"].is_null());
}

#[test]
fn should_report_malformed_retained_evidence_as_a_service_failure() {
    let missing_truncation = json!({
        "arguments": {"text": "abc", "original_bytes": 3},
    });
    let error = evidence_content(&missing_truncation, "arguments", 0, 10).unwrap_err();
    assert_eq!(
        error.into_response().status(),
        StatusCode::SERVICE_UNAVAILABLE
    );
}

#[test]
fn should_report_an_out_of_range_evidence_offset_as_a_bad_request() {
    let evidence = json!({
        "arguments": {"text": "abc", "original_bytes": 3, "truncated": false},
    });
    let error = evidence_content(&evidence, "arguments", 99, 10).unwrap_err();
    assert_eq!(error.into_response().status(), StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn should_reject_an_out_of_range_evidence_text_offset() {
    use crate::inspection::{record_metadata, record_tool};
    let app = crate::app::tests::new_for_test();
    app.inspection.enable_tool_capture();
    app.inspection
        .scope(async {
            record_metadata(&mut json!({"event":"operation_started", "operation_id":1}));
            record_metadata(&mut json!({"event":"tool_finished", "operation_id":1,
                "request":1, "tool":"read_note", "executed":true}));
            record_tool(Some(1), 1, "read_note", &json!({}), "short");
        })
        .await;
    let uri = format!(
        "/api/inspect/operations/1?instance_id={}",
        app.inspection.instance_id
    );
    let (_, timeline_rows) = get(app.clone(), &uri).await;
    let index = timeline_rows["items"][0]["evidence_event_index"]
        .as_u64()
        .unwrap();
    let (status, value) = get(
        app,
        &format!("{uri}&view=evidence&event_index={index}&text_offset=99"),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(value["error"].as_str().unwrap().contains("offset"));
}

#[tokio::test]
async fn should_return_only_the_selected_tool_schema() {
    let app = crate::app::tests::new_for_test();
    let (status, value) = get(app, "/api/inspect/tools?name=read_knowledge&schemas=true").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(value["tools"].as_array().unwrap().len(), 1);
    assert_eq!(value["tools"][0]["name"], "read_knowledge");
    assert_eq!(
        value["tools"][0]["schema"]["properties"]["id"]["type"],
        "string"
    );
}

#[tokio::test]
async fn should_page_read_only_query_text_without_treating_it_as_complete_json() {
    let app = crate::app::tests::new_for_test();
    let (status, value) = send(
        app,
        "/api/inspect/query",
        Some(json!({
            "name":"read_knowledge", "arguments":{"id":"death-announcements"},
            "text":true, "text_offset":10, "text_chars":20,
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        value["result_text"]["text"]
            .as_str()
            .unwrap()
            .chars()
            .count(),
        20
    );
    assert_eq!(value["result_text"]["offset"], 10);
    assert!(value["result"].is_null());
}

#[tokio::test]
async fn should_report_a_trimmed_history_cursor_as_an_evidence_gap() {
    let app = crate::app::tests::new_for_test();
    let old = app
        .notifier()
        .notify(DisplayMessage::new(DisplayMessageKind::User, "old"));
    for _ in 0..550 {
        app.notifier()
            .notify(DisplayMessage::new(DisplayMessageKind::Status, "status"));
    }
    let (status, value) = get(
        app.clone(),
        &format!(
            "/api/inspect/activity?after_id={}&epoch=0&instance_id={}",
            old.0, app.inspection.instance_id,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(value["reset"], true);
    assert_eq!(value["reset_reason"], "history_trimmed");
    assert!(value["oldest_available_id"].as_u64().unwrap() > old.0);
}

#[tokio::test]
async fn should_reject_selected_message_reads_after_identity_changes() {
    let app = crate::app::tests::new_for_test();
    let id = app
        .notifier()
        .notify(DisplayMessage::new(DisplayMessageKind::User, "current"));
    let (status, value) = get(
        app,
        &format!(
            "/api/inspect/activity?message_id={}&epoch=0&instance_id=previous",
            id.0,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert!(value["messages"].is_null());
}
