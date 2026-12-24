use serde_json::{json, Value};

// MCP wraps this JSON in another JSON string; leave room for escaping and its envelope.
pub(crate) const RESPONSE_BYTES: usize = 5 * 1024;

pub(crate) fn text_page(
    text: &str,
    original_bytes: usize,
    capture_truncated: bool,
    offset: usize,
    length: usize,
) -> Result<Value, String> {
    let total = text.chars().count();
    let retained_bytes = text.len();
    if offset > total {
        return Err("Text offset exceeds retained character count.".into());
    }
    let text: String = text.chars().skip(offset).take(length).collect();
    let end = offset + text.chars().count();
    Ok(json!({
        "text": text, "original_bytes": original_bytes,
        "retained_chars": total, "retained_bytes": retained_bytes, "offset": offset,
        "next_offset": (end < total).then_some(end),
        "capture_truncated": capture_truncated,
        "truncated": capture_truncated || offset > 0 || end < total,
    }))
}

/// Pages a selected collection against the serialized response, including its metadata.
pub(crate) fn page(
    mut envelope: Value,
    field: &str,
    rows: &[Value],
    offset: usize,
    limit: usize,
) -> Result<Value, String> {
    if offset > rows.len() {
        return Err("Page offset exceeds matching row count.".into());
    }
    let mut selected = Vec::new();
    for row in rows.iter().skip(offset).take(limit) {
        selected.push(row.clone());
        set_page(&mut envelope, field, &selected, offset, rows.len());
        if envelope.to_string().len() > RESPONSE_BYTES {
            selected.pop();
            break;
        }
    }
    if selected.is_empty() && offset < rows.len() {
        return Err(
            "One row exceeds the response budget; select narrower details or fewer text_chars."
                .into(),
        );
    }
    set_page(&mut envelope, field, &selected, offset, rows.len());
    if envelope.to_string().len() > RESPONSE_BYTES {
        return Err("Response metadata exceeds the inspection budget.".into());
    }
    Ok(envelope)
}

fn set_page(envelope: &mut Value, field: &str, rows: &[Value], offset: usize, total: usize) {
    let end = offset + rows.len();
    envelope[field] = json!(rows);
    envelope["page"] = json!({
        "offset": offset, "returned": rows.len(), "total_matching": total,
        "next_offset": (end < total).then_some(end),
        "response_byte_limit": RESPONSE_BYTES,
        "consistency": "Live snapshots may change between pages; check identities and observation times.",
    });
}

pub(crate) fn summary(op: &Value) -> Value {
    json!({
        "operation_id": op["operation_id"], "started_at_utc": op["started_at_utc"],
        "kind": op["settings"]["kind"], "model": op["settings"]["model"],
        "source": op["dispatch"]["turn_source"].as_str()
            .unwrap_or(if op["settings"]["kind"] == "compaction" { "compaction" } else { "unknown" }),
        "session_id": op["dispatch"]["session_id"],
        "input_notification_ids": op["dispatch"]["input_notification_ids"],
        "notification_epoch": op["dispatch"]["notification_epoch"],
        "outcome": op["terminal"]["outcome"], "latency_ms": op["terminal"]["latency_ms"],
        "requests": op["terminal"]["requests"], "tools": op["terminal"]["tool_executions"],
        "suppressed": op["disposition"]["answer_suppressed"],
        "notes_changed": op["disposition"]["notes_changed"],
        "dropped_events": op["dropped_events"],
    })
}

/// Builds the timeline rows for an already-validated events slice; non-object events and
/// unrecognized event kinds are skipped.
pub(crate) fn timeline(events: &[Value], request: Option<u64>) -> Vec<Value> {
    events.iter().enumerate().filter_map(|(index, event)| {
        let kind = event["event"].as_str()?;
        if request.is_some_and(|number| event["request"].as_u64() != Some(number)) {
            return None;
        }
        match kind {
            "request_started" if events.iter().any(|other|
                other["event"] == "request_finished" && other["request"] == event["request"]) => None,
            "tool_evidence" if index > 0 && events[index - 1]["event"] == "tool_finished"
                && events[index - 1]["request"] == event["request"]
                && events[index - 1]["tool"] == event["tool"] => None,
            "request_started" | "request_finished" | "tool_finished" | "guard" | "recovery"
            | "notification_published" | "tool_evidence" => {
                let mut row = event.as_object()?.clone();
                row.remove("inspection_instance_id");
                row.remove("operation_id");
                row.insert("event_index".into(), json!(index));
                if kind == "tool_evidence" {
                    row.remove("arguments");
                    row.remove("result");
                    row.insert("evidence_event_index".into(), json!(index));
                }
                if kind == "request_finished" {
                    if let Some(start) = events.iter().find(|start|
                        start["event"] == "request_started" && start["request"] == event["request"]) {
                        row.insert("started".into(), json!({
                            "purpose":start["purpose"], "output_limit":start["output_limit"],
                            "timeout_seconds":start["timeout_seconds"], "estimated_input":start["estimated_input"],
                            "tools_disabled":start["tools_disabled"],
                        }));
                    }
                }
                if kind == "tool_finished" {
                    row.insert("evidence_event_index".into(), events.get(index + 1)
                        .filter(|next| next["event"] == "tool_evidence"
                            && next["tool"] == event["tool"] && next["request"] == event["request"])
                        .map_or(Value::Null, |_| json!(index + 1)));
                }
                Some(Value::Object(row))
            }
            _ => None,
        }
    }).collect()
}
