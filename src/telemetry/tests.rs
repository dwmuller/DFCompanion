use super::*;
use tracing_subscriber::prelude::*;

#[test]
fn should_preserve_missing_provider_usage_as_null() {
    let record = serde_json::to_value(RequestUsage::from_genai_usage(
        &Usage::default(),
        "initial request",
    ))
    .unwrap();

    assert_eq!(
        record,
        json!({
            "purpose": "initial request",
            "prompt_tokens": null,
            "cached_prompt_tokens": null,
            "cache_creation_tokens": null,
            "completion_tokens": null,
            "reasoning_tokens": null,
            "total_reported": null,
        })
    );
}

#[test]
fn should_preserve_reported_usage_and_reject_negative_counters() {
    let usage = Usage {
        prompt_tokens: Some(-1),
        prompt_tokens_details: Some(genai::chat::PromptTokensDetails {
            cached_tokens: Some(0),
            cache_creation_tokens: Some(-1),
            ..Default::default()
        }),
        completion_tokens: Some(40),
        completion_tokens_details: Some(genai::chat::CompletionTokensDetails {
            reasoning_tokens: Some(30),
            ..Default::default()
        }),
        total_tokens: Some(40),
    };
    let record =
        serde_json::to_value(RequestUsage::from_genai_usage(&usage, "initial request")).unwrap();

    assert_eq!(
        record,
        json!({
            "purpose": "initial request",
            "prompt_tokens": null,
            "cached_prompt_tokens": 0,
            "cache_creation_tokens": null,
            "completion_tokens": 40,
            "reasoning_tokens": 30,
            "total_reported": 40,
        })
    );
}

struct Directory(PathBuf);

impl Directory {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "dfcompanion-telemetry-{:016x}",
            rand::random::<u64>()
        ));
        fs::create_dir(&path).unwrap();
        Self(path)
    }

    fn records(&self) -> Vec<Value> {
        let mut paths = fs::read_dir(&self.0)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter(|path| telemetry_filename(&path.file_name().unwrap().to_string_lossy()))
            .collect::<Vec<_>>();
        paths.sort();
        paths
            .into_iter()
            .flat_map(|path| {
                fs::read_to_string(path)
                    .unwrap()
                    .lines()
                    .map(|line| serde_json::from_str::<Value>(line).unwrap())
                    .collect::<Vec<_>>()
            })
            .collect()
    }
}

impl Drop for Directory {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

#[test]
fn should_write_only_telemetry_metadata_when_other_tracing_contains_payloads() {
    let directory = Directory::new();
    let (layer, guard) = start(&directory.0, Arc::new(|message| panic!("{message}"))).unwrap();
    let subscriber = tracing_subscriber::registry().with(layer).with(
        tracing_subscriber::fmt::layer()
            .with_writer(std::io::sink)
            .with_filter(tracing_subscriber::filter::LevelFilter::OFF),
    );
    tracing::subscriber::with_default(subscriber, || {
        tracing::info!("secret user text");
        emit(
            "request_finished",
            json!({"usage": {"prompt_tokens": null}, "outcome": "error"}),
        );
    });
    drop(guard);
    let records = directory.records();
    assert_eq!(records.len(), 1);
    let record = &records[0];
    assert_eq!(record["schema_version"], SCHEMA_VERSION);
    assert_eq!(record["event"], "request_finished");
    assert_eq!(record["usage"]["prompt_tokens"], Value::Null);
    assert!(record["run_id"].as_str().is_some_and(|id| !id.is_empty()));
    let executable = std::env::current_exe().unwrap();
    assert_eq!(
        record["executable_path"],
        Value::from(executable.to_string_lossy().as_ref())
    );
    assert_eq!(
        record["executable_mtime_utc"],
        Value::from(
            std::fs::metadata(&executable)
                .unwrap()
                .modified()
                .map(|time| chrono::DateTime::<chrono::Utc>::from(time).to_rfc3339())
                .unwrap()
        )
    );
    assert!(!record.to_string().contains("secret user text"));
}

#[test]
fn should_rotate_and_retain_bounded_files_without_deleting_unrelated_files() {
    let directory = Directory::new();
    let unrelated = directory.0.join("companion-not-telemetry.jsonl");
    fs::write(&unrelated, "keep").unwrap();
    let (layer, guard) = start_with_limits(
        &directory.0,
        Arc::new(|message| panic!("{message}")),
        2048,
        3,
    )
    .unwrap();
    tracing::subscriber::with_default(tracing_subscriber::registry().with(layer), || {
        for index in 0..20 {
            emit(
                "fixture",
                json!({"index": index, "padding": "x".repeat(900)}),
            );
        }
    });
    drop(guard);
    let records = directory.records();
    assert_eq!(records.last().unwrap()["index"], 19);
    let paths = fs::read_dir(&directory.0)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| telemetry_filename(&path.file_name().unwrap().to_string_lossy()))
        .collect::<Vec<_>>();
    assert_eq!(paths.len(), 3);
    assert!(paths
        .iter()
        .all(|path| fs::metadata(path).unwrap().len() <= 2048));
    assert_eq!(fs::read_to_string(unrelated).unwrap(), "keep");
}

#[tokio::test]
async fn should_keep_opt_in_tool_evidence_out_of_disk_telemetry() {
    use tracing::instrument::WithSubscriber;
    let directory = Directory::new();
    let (layer, guard) = start(&directory.0, Arc::new(|message| panic!("{message}"))).unwrap();
    let inspection = crate::inspection::Inspection::new();
    inspection.enable_tool_capture();
    inspection
        .scope(async {
            emit("operation_started", json!({"operation_id": 1}));
            crate::inspection::record_tool(
                Some(1),
                1,
                "read_knowledge",
                &json!({"id":"private argument"}),
                "private result",
            );
        })
        .with_subscriber(tracing_subscriber::registry().with(layer))
        .await;
    drop(guard);
    let disk = directory.records();
    assert_eq!(disk.len(), 1);
    assert_eq!(disk[0]["inspection_instance_id"], inspection.instance_id);
    assert!(!disk[0].to_string().contains("private"));
    let operation = inspection.operation(1).unwrap().unwrap().to_string();
    assert!(operation.contains("private argument"));
    assert!(operation.contains("private result"));
}

#[test]
fn should_drain_all_accepted_records_when_writer_guard_is_dropped() {
    let directory = Directory::new();
    let (layer, guard) = start(&directory.0, Arc::new(|message| panic!("{message}"))).unwrap();
    tracing::subscriber::with_default(tracing_subscriber::registry().with(layer), || {
        for index in 0..100 {
            emit("fixture", json!({"index": index}));
        }
    });
    drop(guard);
    assert_eq!(directory.records().len(), 100);
}

#[test]
fn should_report_loss_without_blocking_when_queue_is_full() {
    let (sender, receiver) = mpsc::sync_channel(1);
    let warnings = Arc::new(Mutex::new(Vec::new()));
    let captured = warnings.clone();
    let shared = Arc::new(Shared {
        sender: Mutex::new(Some(sender)),
        lost: AtomicU64::new(0),
        report: Arc::new(move |message| captured.lock().unwrap().push(message.to_owned())),
    });
    let layer = TelemetryLayer {
        shared: shared.clone(),
        run_id: "fixture".to_owned(),
    };
    tracing::subscriber::with_default(tracing_subscriber::registry().with(layer), || {
        for _ in 0..3 {
            emit("fixture", json!({}));
        }
    });
    assert_eq!(shared.lost.load(Ordering::Relaxed), 2);
    assert!(receiver.try_recv().is_ok());
    report_loss(&shared);
    assert!(warnings
        .lock()
        .unwrap()
        .iter()
        .any(|message| message.contains("lost 2 record")));
}

#[test]
fn should_return_an_error_when_telemetry_directory_cannot_be_created() {
    let directory = Directory::new();
    let file = directory.0.join("file");
    fs::write(&file, "").unwrap();
    assert!(start(&file, Arc::new(|message| panic!("{message}"))).is_err());
}

#[test]
fn should_mark_capture_incomplete_when_a_record_exceeds_the_size_bound() {
    let directory = Directory::new();
    let warnings = Arc::new(Mutex::new(Vec::new()));
    let captured = warnings.clone();
    let (layer, guard) = start(
        &directory.0,
        Arc::new(move |message| {
            captured.lock().unwrap().push(message.to_owned());
        }),
    )
    .unwrap();
    tracing::subscriber::with_default(tracing_subscriber::registry().with(layer), || {
        emit(
            "oversized",
            json!({"padding": "x".repeat(MAX_RECORD_BYTES)}),
        );
    });
    drop(guard);
    let records = directory.records();
    assert_eq!(records.len(), 1);
    assert_eq!(records[0]["event"], "telemetry_loss");
    assert_eq!(records[0]["lost_records"], 1);
    assert_eq!(records[0]["capture_incomplete"], true);
    assert!(!warnings.lock().unwrap().is_empty());
}

#[tokio::test]
async fn should_correlate_concurrent_operations_and_record_failed_attempts_without_payloads() {
    use tracing::instrument::WithSubscriber;
    let directory = Directory::new();
    let (layer, guard) = start(&directory.0, Arc::new(|message| panic!("{message}"))).unwrap();
    let configuration = AiConfiguration {
        id: "profile".to_owned(),
        name: "private name".to_owned(),
        model_id: "model".to_owned(),
        url: "https://private.example/".to_owned(),
        persona_text: "private persona".to_owned(),
        interaction_method: genai::adapter::AdapterKind::OpenAI,
        context_window_tokens: 32768,
        max_output_tokens: 8192,
        reasoning_mode: crate::ai_config::ReasoningMode::Low,
        pricing: crate::ai_config::ModelPricing::default(),
    };
    async {
        let (failed, succeeded) = tokio::join!(
            operation("turn", &configuration, async {
                emit("request_started", json!({}));
                tokio::task::yield_now().await;
                emit("recovery", json!({"reason": "transient_request"}));
                Err::<(), _>(TurnError::Failed("private error body".to_owned()))
            }),
            operation("turn", &configuration, async {
                emit("request_started", json!({}));
                tokio::task::yield_now().await;
                Ok(())
            })
        );
        assert!(failed.is_err() && succeeded.is_ok());
    }
    .with_subscriber(tracing_subscriber::registry().with(layer))
    .await;
    drop(guard);
    let records = directory.records();
    let ends = records
        .iter()
        .filter(|record| record["event"] == "operation_finished")
        .collect::<Vec<_>>();
    assert_eq!(ends.len(), 2);
    assert_ne!(ends[0]["operation_id"], ends[1]["operation_id"]);
    assert!(ends.iter().any(|record| record["outcome"] == "failed"
        && record["recoveries"] == 1
        && record["first_attempt_success"] == false));
    assert!(ends
        .iter()
        .any(|record| record["outcome"] == "completed" && record["first_attempt_success"] == true));
    assert!(records
        .iter()
        .all(|record| record["settings"]["model"] == "model"
            && record["settings"]["profile_id"] == "profile"));
    assert!(!serde_json::to_string(&records).unwrap().contains("private"));
}
#[test]
fn should_record_known_session_cancellation_causes_without_input_payloads() {
    use crate::{
        chat_session::{ChatSession, Context, GameObservation},
        notifications::NotificationId,
    };
    let directory = Directory::new();
    let (layer, guard) = start(&directory.0, Arc::new(|message| panic!("{message}"))).unwrap();
    let configuration = AiConfiguration {
        id: "profile".to_owned(),
        name: String::new(),
        model_id: "model".to_owned(),
        url: "http://localhost/".to_owned(),
        persona_text: String::new(),
        interaction_method: genai::adapter::AdapterKind::OpenAI,
        context_window_tokens: crate::ai_config::DEFAULT_CONTEXT_WINDOW_TOKENS,
        max_output_tokens: crate::ai_config::DEFAULT_MAX_OUTPUT_TOKENS,
        reasoning_mode: crate::ai_config::ReasoningMode::Default,
        pricing: crate::ai_config::ModelPricing::default(),
    };
    let context = Context {
        configuration: Ok(Some(configuration)),
        event_turns: true,
        periodic_turns: true,
        next_note_id: 1,
        budget: crate::budget::BudgetAssessment::Allowed,
        game: GameObservation::default(),
    };
    tracing::subscriber::with_default(tracing_subscriber::registry().with(layer), || {
        for cause in ["pause", "hidden"] {
            let mut session = ChatSession::new();
            if cause == "hidden" {
                session.startup_orientation(&context, "private orientation".to_owned());
            } else {
                session.user_request(
                    &context,
                    "private request".to_owned(),
                    Some(NotificationId(1)),
                );
            }
            match cause {
                "pause" => session.set_paused(&context, true),
                "hidden" => session.discard_unnotified_work(),
                _ => unreachable!(),
            };
        }
        {
            let mut session = ChatSession::new();
            session.user_request(
                &context,
                "private request".to_owned(),
                Some(NotificationId(1)),
            );
            session
                .rollback(&context, NotificationId(1), String::new())
                .0
                .unwrap();
        }
        let mut session = ChatSession::new();
        session.startup_orientation(&context, "private orientation".to_owned());
        session.reset_for_fortress();
    });
    drop(guard);
    let records = directory.records();
    let cancellations = records
        .iter()
        .filter(|record| record["event"] == "cancellation_requested")
        .collect::<Vec<_>>();
    assert_eq!(
        cancellations
            .iter()
            .map(|record| record["cause"].as_str().unwrap())
            .collect::<Vec<_>>(),
        [
            "paused",
            "hidden_input_removed",
            "rollback",
            "fortress_changed"
        ]
    );
    assert!(cancellations
        .iter()
        .all(|record| record["kind"] == "turn" && record["turn_id"] == 0));
    assert!(!serde_json::to_string(&records).unwrap().contains("private"));
}
