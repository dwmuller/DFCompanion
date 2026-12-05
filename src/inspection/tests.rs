use super::*;

#[tokio::test]
async fn should_capture_tool_payloads_only_when_enabled() {
    let inspection = Inspection::new();
    inspection
        .scope(async {
            record_metadata(&mut json!({"event": "operation_started", "operation_id": 1}));
            record_tool(
                Some(1),
                1,
                "read_knowledge",
                &json!({"id":"first"}),
                "not captured",
            );
            inspection.enable_tool_capture();
            record_tool(
                Some(1),
                2,
                "read_knowledge",
                &json!({"id":"second"}),
                "captured",
            );
        })
        .await;
    let op = inspection.operation(1).unwrap().unwrap();
    let evidence: Vec<_> = op["events"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|event| event["event"] == "tool_evidence")
        .collect();
    assert_eq!(evidence.len(), 1);
    assert_eq!(evidence[0]["result"]["text"], "captured");
}

#[tokio::test]
async fn should_report_dropped_evidence_and_keep_terminal_metadata_at_capacity() {
    let inspection = Inspection::new();
    inspection.enable_tool_capture();
    inspection.scope(async {
        record_metadata(&mut json!({"event": "operation_started", "operation_id": 1}));
        for _ in 0..100 {
            record_tool(Some(1), 1, "read_knowledge", &json!({}), &"x".repeat(TEXT_BYTES));
        }
        record_metadata(&mut json!({"event": "turn_committed", "operation_id": 1, "answer_suppressed": true}));
        record_metadata(&mut json!({"event": "operation_finished", "operation_id": 1, "outcome": "completed"}));
    }).await;
    let op = inspection.operation(1).unwrap().unwrap();
    assert!(op["dropped_events"].as_u64().unwrap() > 0);
    assert_eq!(op["terminal"]["outcome"], "completed");
    let recent = inspection.recent().unwrap();
    assert_eq!(
        recent["operations"][0]["disposition"]["answer_suppressed"],
        true
    );
    let ops = inspection.operations.lock().unwrap();
    assert!(ops[0].bytes <= OPERATION_BYTES);
}

#[tokio::test]
async fn should_evict_old_operations_without_recreating_them() {
    let inspection = Inspection::new();
    inspection
        .scope(async {
            for id in 1..=RETAINED_OPERATIONS + 1 {
                record_metadata(&mut json!({"event": "operation_started", "operation_id": id}));
            }
            record_metadata(&mut json!({"event": "operation_finished", "operation_id": 1}));
        })
        .await;
    assert!(inspection.operation(1).unwrap().is_none());
    assert!(inspection
        .operation((RETAINED_OPERATIONS + 1) as u64)
        .unwrap()
        .is_some());
}

#[test]
fn should_truncate_text_at_utf8_boundaries_with_explicit_original_length() {
    let text = "\u{20ac}".repeat(TEXT_BYTES);
    let value = excerpt(&text);
    assert!(value.truncated);
    assert!(value.text.len() <= TEXT_BYTES);
    assert_eq!(value.original_bytes, text.len());
}

#[test]
fn should_report_oversized_rows_instead_of_returning_an_empty_success() {
    let rows = vec![json!({"text": "\u{0001}".repeat(2000)})];
    assert!(views::page(json!({}), "items", &rows, 0, 10).is_err());
}

#[test]
fn should_resume_serialized_pages_without_losing_rows() {
    let rows: Vec<_> = (0..20)
        .map(|id| json!({"id":id, "text":"\\\"".repeat(200)}))
        .collect();
    let first = views::page(json!({"identity":"same"}), "items", &rows, 0, 20).unwrap();
    let next = first["page"]["next_offset"].as_u64().unwrap() as usize;
    let second = views::page(json!({"identity":"same"}), "items", &rows, next, 20).unwrap();
    assert_eq!(second["items"][0]["id"], next);
    assert!(first.to_string().len() <= views::RESPONSE_BYTES);
    assert!(second.to_string().len() <= views::RESPONSE_BYTES);
}
