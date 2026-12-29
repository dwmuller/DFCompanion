//! Metadata-only Companion telemetry. Payloads and provider error bodies must
//! never be passed to `emit`.

use std::{
    cell::RefCell,
    env,
    fs::{self, File, OpenOptions},
    future::Future,
    io::{self, Write},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicU64, Ordering},
        mpsc::{self, RecvTimeoutError, SyncSender, TrySendError},
        Arc, Mutex, OnceLock,
    },
    thread::JoinHandle,
    time::{Duration, Instant},
};

use genai::chat::Usage;
use serde_json::{json, Value};
use tracing::{field::Visit, Event, Subscriber};
use tracing_subscriber::{layer::Context, Layer};

use crate::{ai::TurnError, ai_config::AiConfiguration};

pub const TARGET: &str = "dfcompanion::telemetry";
const SCHEMA_VERSION: u32 = 1;
const QUEUE_CAPACITY: usize = 1024;
const MAX_RECORD_BYTES: usize = 16 * 1024;
const FILE_BYTES: u64 = 8 * 1024 * 1024;
const RETAINED_FILES: usize = 8;
static NEXT_OPERATION: AtomicU64 = AtomicU64::new(1);

#[derive(Clone, Copy, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum CancellationCause {
    HiddenInputRemoved,
    Paused,
    Rollback,
    FortressChanged,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ToolFailureCategory {
    InvalidArguments,
    FortressUnavailable,
    SessionCheck,
    UnknownTool,
    UnavailableContext,
    QueryTask,
    ToolCallLimit,
    InputBudget,
    Unknown,
}

#[derive(serde::Serialize)]
pub(crate) struct RequestUsage {
    purpose: String,
    prompt_tokens: Option<u64>,
    cached_prompt_tokens: Option<u64>,
    cache_creation_tokens: Option<u64>,
    completion_tokens: Option<u64>,
    reasoning_tokens: Option<u64>,
    total_reported: Option<u64>,
}

impl RequestUsage {
    pub(crate) fn from_genai_usage(usage: &Usage, purpose: &str) -> Self {
        Self {
            prompt_tokens: usage.prompt_tokens.and_then(|t| u64::try_from(t).ok()),
            cached_prompt_tokens: usage
                .prompt_tokens_details
                .as_ref()
                .and_then(|d| d.cached_tokens.and_then(|t| u64::try_from(t).ok())),
            cache_creation_tokens: usage
                .prompt_tokens_details
                .as_ref()
                .and_then(|d| d.cache_creation_tokens.and_then(|t| u64::try_from(t).ok())),
            completion_tokens: usage.completion_tokens.and_then(|t| u64::try_from(t).ok()),
            reasoning_tokens: usage
                .completion_tokens_details
                .as_ref()
                .and_then(|details| details.reasoning_tokens)
                .and_then(|tokens| u64::try_from(tokens).ok()),
            total_reported: usage.total_tokens.and_then(|t| u64::try_from(t).ok()),
            purpose: purpose.to_string(),
        }
    }
}

tokio::task_local! {
    static OPERATION: RefCell<Operation>;
}

struct Operation {
    id: u64,
    settings: Value,
    requests: usize,
    tool_responses: usize,
    tool_executions: usize,
    guard_hits: usize,
    recoveries: usize,
    commit_outcome: Option<&'static str>,
}

/// Runs a Companion operation with correlation and terminal metadata, including
/// errors before the first provider call. Does not expose error text.
pub async fn operation<T>(
    kind: &'static str,
    configuration: &AiConfiguration,
    future: impl Future<Output = Result<T, TurnError>>,
) -> Result<T, TurnError> {
    let context = Operation {
        id: NEXT_OPERATION.fetch_add(1, Ordering::Relaxed),
        settings: json!({
            "kind": kind, "model": configuration.model_id, "profile_id": configuration.id,
            "adapter": configuration.interaction_method.as_str(),
            "reasoning": configuration.reasoning_mode.name(),
            "input_budget": configuration.input_token_budget(),
            "output_limit": configuration.max_output_tokens,
            "context_window": configuration.context_window_tokens,
            "policy": crate::ai::LIMIT_POLICY,
            "history_message_limit": crate::ai::MAX_HISTORY_MESSAGES,
            "tool_call_limit": crate::ai_tools::MAX_TOOL_CALLS_PER_TURN,
            "keep_recent_messages": crate::ai::COMPACTION_KEEP_RECENT_MESSAGES,
            "summary_token_target": crate::ai::COMPACTION_SUMMARY_TOKEN_TARGET,
            "summary_token_limit": crate::ai::COMPACTION_SUMMARY_TOKEN_HARD_LIMIT,
            "snapshot_byte_limit": crate::ai::MAX_SNAPSHOT_BYTES,
            "request_timeout_seconds": crate::ai::REQUEST_TIMEOUT_SECONDS,
            "transient_retries": 1,
        }),
        requests: 0,
        tool_responses: 0,
        tool_executions: 0,
        guard_hits: 0,
        recoveries: 0,
        commit_outcome: None,
    };
    OPERATION
        .scope(RefCell::new(context), async {
            let started = Instant::now();
            emit("operation_started", json!({}));
            let result = future.await;
            let outcome = match &result {
                Ok(_) => "completed",
                Err(TurnError::Cancelled) => "cancelled",
                Err(TurnError::Failed(_)) => "failed",
            };
            let totals = OPERATION.with(|state| {
                let state = state.borrow();
                let outcome = state.commit_outcome.unwrap_or(outcome);
                json!({
                    "kind": kind, "outcome": outcome,
                    "latency_ms": started.elapsed().as_millis() as u64,
                    "requests": state.requests,
                    "tool_responses": state.tool_responses,
                    "tool_executions": state.tool_executions,
                    "guard_hits": state.guard_hits,
                    "recoveries": state.recoveries,
                    "first_attempt_success": outcome == "completed" && state.recoveries == 0,
                })
            });
            emit("operation_finished", totals);
            result
        })
        .await
}

pub(crate) fn emit(event: &'static str, mut metadata: Value) {
    let _ = OPERATION.try_with(|context| {
        let mut context = context.borrow_mut();
        metadata["operation_id"] = json!(context.id);
        metadata["settings"] = context.settings.clone();
        match event {
            "request_started" => context.requests += 1,
            "tool_finished" => {
                context.tool_responses += 1;
                context.tool_executions += usize::from(metadata["executed"] == true);
            }
            "guard" => context.guard_hits += 1,
            "recovery" => context.recoveries += 1,
            "turn_rejected" | "compaction_rejected" => context.commit_outcome = Some("failed"),
            "turn_committed" if metadata["exploration_limited"] == true => {
                context.commit_outcome = Some("partial")
            }
            "turn_discarded" | "compaction_discarded" => {
                context.commit_outcome = Some(if metadata["reason"] == "cancelled" {
                    "cancelled"
                } else {
                    "discarded"
                })
            }
            _ => {}
        }
    });
    metadata["event"] = json!(event);
    crate::inspection::record_metadata(&mut metadata);
    tracing::info!(target: TARGET, telemetry = metadata.to_string().as_str());
}

pub(crate) fn current_operation_id() -> Option<u64> {
    OPERATION.try_with(|context| context.borrow().id).ok()
}

type Reporter = Arc<dyn Fn(&str) + Send + Sync>;

struct Shared {
    sender: Mutex<Option<SyncSender<Vec<u8>>>>,
    lost: AtomicU64,
    report: Reporter,
}

pub struct TelemetryLayer {
    shared: Arc<Shared>,
    run_id: String,
}

/// Owns the writer lifetime. Dropping it closes the queue, drains accepted
/// records, syncs the last file and joins the writer.
pub struct TelemetryGuard {
    shared: Arc<Shared>,
    writer: Option<JoinHandle<()>>,
}

impl Drop for TelemetryGuard {
    fn drop(&mut self) {
        self.shared.sender.lock().unwrap().take();
        if self
            .writer
            .take()
            .is_some_and(|writer| writer.join().is_err())
        {
            (self.shared.report)("Companion telemetry writer panicked; records may be missing.");
        }
    }
}

pub fn start(directory: &Path, report: Reporter) -> io::Result<(TelemetryLayer, TelemetryGuard)> {
    start_with_limits(directory, report, FILE_BYTES, RETAINED_FILES)
}

fn start_with_limits(
    directory: &Path,
    report: Reporter,
    file_bytes: u64,
    retained_files: usize,
) -> io::Result<(TelemetryLayer, TelemetryGuard)> {
    let run_id = format!(
        "{}-{:016x}",
        chrono::Utc::now().format("%Y%m%dT%H%M%S%.3fZ"),
        rand::random::<u64>()
    );
    let mut files = Files::new(directory, &run_id, file_bytes, retained_files)?;
    let (sender, receiver) = mpsc::sync_channel(QUEUE_CAPACITY);
    let shared = Arc::new(Shared {
        sender: Mutex::new(Some(sender)),
        lost: AtomicU64::new(0),
        report,
    });
    let state = shared.clone();
    let writer_run = run_id.clone();
    let writer = std::thread::Builder::new()
        .name("companion-telemetry".to_owned())
        .spawn(move || {
            let mut failed = false;
            let mut last_report = Instant::now();
            let mut capture_loss = 0;
            loop {
                match receiver.recv_timeout(Duration::from_secs(1)) {
                    Ok(record) => {
                        if let Err(error) = files.write(&record) {
                            state.lost.fetch_add(1, Ordering::Relaxed);
                            if !failed {
                                (state.report)(&format!(
                                    "Companion telemetry write failed: {error}. Records are being lost."
                                ));
                            }
                            failed = true;
                        } else {
                            failed = false;
                        }
                    }
                    Err(RecvTimeoutError::Timeout) => {}
                    Err(RecvTimeoutError::Disconnected) => break,
                }
                if last_report.elapsed() >= Duration::from_secs(1) {
                    capture_loss += report_loss(&state);
                    if !failed && capture_loss > 0 {
                        match files.write(&record_bytes(json!({
                            "event": "telemetry_loss", "lost_records": capture_loss,
                            "capture_incomplete": true,
                        }), &writer_run)) {
                            Ok(()) => capture_loss = 0,
                            Err(error) => {
                                failed = true;
                                (state.report)(&format!("Could not record telemetry loss: {error}"));
                            }
                        }
                    }
                    last_report = Instant::now();
                }
            }
            capture_loss += report_loss(&state);
            if capture_loss > 0 {
                if let Err(error) = files.write(&record_bytes(json!({
                    "event": "telemetry_loss", "lost_records": capture_loss,
                    "capture_incomplete": true,
                }), &writer_run)) {
                    (state.report)(&format!("Could not record telemetry loss: {error}"));
                }
            }
            if let Err(error) = files.sync() {
                (state.report)(&format!("Could not flush Companion telemetry: {error}"));
            }
        })?;
    Ok((
        TelemetryLayer {
            shared: shared.clone(),
            run_id,
        },
        TelemetryGuard {
            shared,
            writer: Some(writer),
        },
    ))
}

fn report_loss(state: &Shared) -> u64 {
    let lost = state.lost.swap(0, Ordering::Relaxed);
    if lost > 0 {
        (state.report)(&format!(
            "Companion telemetry lost {lost} record(s); this capture is incomplete."
        ));
    }
    lost
}

#[derive(Default)]
struct MetadataVisitor {
    value: Option<Value>,
}

impl Visit for MetadataVisitor {
    fn record_str(&mut self, field: &tracing::field::Field, value: &str) {
        if field.name() == "telemetry" {
            self.value = serde_json::from_str(value).ok();
        }
    }

    fn record_debug(&mut self, _: &tracing::field::Field, _: &dyn std::fmt::Debug) {}
}

impl<S: Subscriber> Layer<S> for TelemetryLayer {
    fn on_event(&self, event: &Event<'_>, _: Context<'_, S>) {
        if event.metadata().target() != TARGET {
            return;
        }
        let mut visitor = MetadataVisitor::default();
        event.record(&mut visitor);
        let Some(value) = visitor.value.filter(Value::is_object) else {
            self.shared.lost.fetch_add(1, Ordering::Relaxed);
            return;
        };
        let record = record_bytes(value, &self.run_id);
        if record.len() > MAX_RECORD_BYTES {
            self.shared.lost.fetch_add(1, Ordering::Relaxed);
            return;
        }
        if let Some(sender) = self.shared.sender.lock().unwrap().as_ref() {
            match sender.try_send(record) {
                Ok(()) => {}
                Err(TrySendError::Full(_)) => {
                    self.shared.lost.fetch_add(1, Ordering::Relaxed);
                }
                Err(TrySendError::Disconnected(_)) => {
                    if self.shared.lost.fetch_add(1, Ordering::Relaxed) == 0 {
                        (self.shared.report)(
                            "Companion telemetry writer stopped; records are being lost.",
                        );
                    }
                }
            }
        }
    }
}

/// Identity of the running image: where it lives and when it was linked.
///
/// Windows denies write access to a loaded image, so both values stay fixed for
/// the process lifetime. Together they answer the only question the previous
/// source fingerprint could answer -- whether two runs used the same artifact --
/// without hashing any content or holding locks. The lookup is deferred to the
/// first record so a run with telemetry disabled never touches the filesystem.
fn executable_identity() -> &'static (String, String) {
    static IDENTITY: OnceLock<(String, String)> = OnceLock::new();
    IDENTITY.get_or_init(|| {
        let Ok(path) = env::current_exe() else {
            return ("unknown".to_owned(), "unknown".to_owned());
        };
        let modified = fs::metadata(&path)
            .and_then(|metadata| metadata.modified())
            .map(|time| chrono::DateTime::<chrono::Utc>::from(time).to_rfc3339())
            .unwrap_or_else(|_| "unknown".to_owned());
        (path.to_string_lossy().into_owned(), modified)
    })
}

fn record_bytes(mut value: Value, run_id: &str) -> Vec<u8> {
    let (executable_path, executable_mtime_utc) = executable_identity();
    value["schema_version"] = json!(SCHEMA_VERSION);
    value["run_id"] = json!(run_id);
    value["executable_path"] = json!(executable_path);
    value["executable_mtime_utc"] = json!(executable_mtime_utc);
    value["app_version"] = json!(env!("CARGO_PKG_VERSION"));
    value["timestamp"] = json!(chrono::Utc::now().to_rfc3339());
    let mut record = value.to_string().into_bytes();
    record.push(b'\n');
    record
}

struct Files {
    directory: PathBuf,
    run_id: String,
    sequence: u32,
    file: File,
    bytes: u64,
    max_bytes: u64,
    retained: usize,
}

impl Files {
    fn new(directory: &Path, run_id: &str, max_bytes: u64, retained: usize) -> io::Result<Self> {
        fs::create_dir_all(directory)?;
        let file = Self::open(directory, run_id, 0)?;
        let files = Self {
            directory: directory.to_owned(),
            run_id: run_id.to_owned(),
            sequence: 0,
            file,
            bytes: 0,
            max_bytes,
            retained,
        };
        files.prune()?;
        Ok(files)
    }

    fn open(directory: &Path, run_id: &str, sequence: u32) -> io::Result<File> {
        OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(directory.join(format!("companion-{run_id}-{sequence:010}.jsonl")))
    }

    fn prune(&self) -> io::Result<()> {
        let mut paths = Vec::new();
        let current = self.directory.join(format!(
            "companion-{}-{:010}.jsonl",
            self.run_id, self.sequence
        ));
        for entry in fs::read_dir(&self.directory)? {
            let entry = entry?;
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if telemetry_filename(&name) && entry.path() != current && entry.file_type()?.is_file()
            {
                paths.push(entry.path());
            }
        }
        paths.sort();
        let remove = (paths.len() + 1).saturating_sub(self.retained);
        for path in paths.into_iter().take(remove) {
            fs::remove_file(path)?;
        }
        Ok(())
    }

    fn write(&mut self, record: &[u8]) -> io::Result<()> {
        self.prune()?;
        if self.bytes > 0 && self.bytes + record.len() as u64 > self.max_bytes {
            self.sync()?;
            let sequence = self
                .sequence
                .checked_add(1)
                .ok_or_else(|| io::Error::other("Telemetry file sequence exhausted"))?;
            self.file = Self::open(&self.directory, &self.run_id, sequence)?;
            self.sequence = sequence;
            self.bytes = 0;
            self.prune()?;
        }
        if let Err(error) = self.file.write_all(record) {
            // A failed write can leave a partial line. Resume in a fresh file.
            self.bytes = self.max_bytes;
            return Err(error);
        }
        self.bytes += record.len() as u64;
        Ok(())
    }

    fn sync(&self) -> io::Result<()> {
        self.file.sync_data()
    }
}

fn telemetry_filename(name: &str) -> bool {
    static PATTERN: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    PATTERN
        .get_or_init(|| {
            regex::Regex::new(
                r"^companion-[0-9]{8}T[0-9]{6}\.[0-9]{3}Z-[0-9a-f]{16}-[0-9]{6,10}\.jsonl$",
            )
            .expect("Valid telemetry filename pattern")
        })
        .is_match(name)
}

#[cfg(test)]
mod tests;
