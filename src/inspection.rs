//! Bounded, process-local review data. Tool payloads are opt-in and never telemetry.

use std::{
    collections::VecDeque,
    future::Future,
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc, Mutex,
    },
};

use serde::Serialize;
use serde_json::{json, Value};
use tokio::sync::Semaphore;

const RETAINED_OPERATIONS: usize = 32;
const OPERATION_BYTES: usize = 128 * 1024;
const TEXT_BYTES: usize = 8 * 1024;

pub(crate) mod views;

tokio::task_local! {
    static CURRENT: Arc<Inspection>;
}

pub struct Inspection {
    pub instance_id: String,
    capture_tools: AtomicBool,
    evicted_operations: AtomicU64,
    operations: Mutex<VecDeque<Operation>>,
    pub query_slot: Arc<Semaphore>,
}

#[derive(Clone, Serialize)]
struct Operation {
    operation_id: u64,
    started_at_utc: String,
    settings: Value,
    dispatch: Value,
    disposition: Value,
    terminal: Value,
    dropped_events: usize,
    events: Vec<Value>,
    #[serde(skip)]
    bytes: usize,
}

#[derive(Serialize)]
pub(crate) struct TextExcerpt {
    text: String,
    original_bytes: usize,
    truncated: bool,
}

pub(crate) fn excerpt(text: &str) -> TextExcerpt {
    let mut end = text.len().min(TEXT_BYTES);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    TextExcerpt {
        text: text[..end].to_owned(),
        original_bytes: text.len(),
        truncated: end != text.len(),
    }
}

impl Inspection {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            instance_id: format!("{:032x}", rand::random::<u128>()),
            capture_tools: AtomicBool::new(false),
            evicted_operations: AtomicU64::new(0),
            operations: Mutex::new(VecDeque::new()),
            query_slot: Arc::new(Semaphore::new(1)),
        })
    }

    pub fn enable_tool_capture(&self) {
        self.capture_tools.store(true, Ordering::Relaxed);
    }

    pub fn captures_tools(&self) -> bool {
        self.capture_tools.load(Ordering::Relaxed)
    }

    pub async fn scope<T>(self: &Arc<Self>, future: impl Future<Output = T>) -> T {
        CURRENT.scope(self.clone(), future).await
    }

    pub fn recent(&self) -> Result<Value, String> {
        let operations = self
            .operations
            .lock()
            .map_err(|_| "Inspection data is unavailable.")?;
        Ok(json!({
            "retained_operation_limit": RETAINED_OPERATIONS,
            "event_bytes_per_operation_limit": OPERATION_BYTES,
            "evicted_operations": self.evicted_operations.load(Ordering::Relaxed),
            "tool_evidence_enabled": self.captures_tools(),
            "operations": operations.iter().rev().map(|op| json!({
                "operation_id": op.operation_id, "started_at_utc": op.started_at_utc,
                "settings": op.settings, "dispatch": op.dispatch, "disposition": op.disposition, "terminal": op.terminal,
                "dropped_events": op.dropped_events,
            })).collect::<Vec<_>>(),
        }))
    }

    pub fn operation(&self, id: u64) -> Result<Option<Value>, String> {
        let operations = self
            .operations
            .lock()
            .map_err(|_| "Inspection data is unavailable.")?;
        operations
            .iter()
            .find(|op| op.operation_id == id)
            .map(serde_json::to_value)
            .transpose()
            .map_err(|error| error.to_string())
    }

    fn record(&self, metadata: &Value) -> Result<(), String> {
        let Some(id) = metadata["operation_id"].as_u64() else {
            return Ok(());
        };
        let mut operations = self
            .operations
            .lock()
            .map_err(|_| "Inspection data is unavailable.")?;
        if metadata["event"] == "operation_started" {
            if operations.len() == RETAINED_OPERATIONS {
                operations.pop_front();
                self.evicted_operations.fetch_add(1, Ordering::Relaxed);
            }
            operations.push_back(Operation {
                operation_id: id,
                started_at_utc: chrono::Utc::now().to_rfc3339(),
                settings: metadata["settings"].clone(),
                dispatch: Value::Null,
                disposition: Value::Null,
                terminal: Value::Null,
                dropped_events: 0,
                events: Vec::new(),
                bytes: 0,
            });
        }
        let Some(op) = operations.iter_mut().find(|op| op.operation_id == id) else {
            return Ok(());
        };
        let mut event = metadata.clone();
        event
            .as_object_mut()
            .ok_or("Invalid inspection event.")?
            .remove("settings");
        event["observed_at_utc"] = json!(chrono::Utc::now().to_rfc3339());
        if matches!(
            event["event"].as_str(),
            Some("turn_dispatched" | "compaction_dispatched")
        ) {
            op.dispatch = event.clone();
        }
        if event["event"] == "operation_finished" {
            op.terminal = event.clone();
        }
        if matches!(
            event["event"].as_str(),
            Some(
                "turn_committed"
                    | "turn_rejected"
                    | "turn_discarded"
                    | "compaction_applied"
                    | "compaction_rejected"
                    | "compaction_discarded"
            )
        ) {
            op.disposition = event.clone();
        }
        let size = serde_json::to_vec(&event)
            .map_err(|error| error.to_string())?
            .len();
        if op.bytes.saturating_add(size) <= OPERATION_BYTES {
            op.bytes += size;
            op.events.push(event);
        } else {
            op.dropped_events += 1;
        }
        Ok(())
    }
}

/// Adds a process identity for joining live inspection with telemetry files.
pub(crate) fn record_metadata(metadata: &mut Value) {
    let _ = CURRENT.try_with(|inspection| {
        metadata["inspection_instance_id"] = json!(inspection.instance_id);
        if let Err(error) = inspection.record(metadata) {
            tracing::warn!(%error, "Could not retain inspection metadata");
        }
    });
}

pub(crate) fn record_tool(
    operation_id: Option<u64>,
    request: usize,
    name: &str,
    arguments: &Value,
    result: &str,
) {
    let _ = CURRENT.try_with(|inspection| {
        if !inspection.captures_tools() {
            return;
        }
        let event = json!({
            "operation_id": operation_id, "event": "tool_evidence", "request": request,
            "tool": name, "arguments": excerpt(&arguments.to_string()), "result": excerpt(result),
        });
        if let Err(error) = inspection.record(&event) {
            tracing::warn!(%error, "Could not retain inspection tool evidence");
        }
    });
}

#[cfg(test)]
mod tests;
