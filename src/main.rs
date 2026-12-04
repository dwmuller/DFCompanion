use std::{
    ffi::OsString,
    fs::File,
    net::SocketAddr,
    path::{Path, PathBuf},
    sync::Mutex,
};

use anyhow::{anyhow, Context};
use dfcompanion::{
    app::CompanionApp,
    notifications::{DisplayMessage, DisplayMessageKind, Notifier},
    telemetry,
    user_events::UserEventLayer,
    web,
};
use tokio::net::TcpListener;
use tracing_subscriber::{
    self, fmt::format::FmtSpan, fmt::MakeWriter, layer::SubscriberExt, registry::LookupSpan,
    util::SubscriberInitExt, EnvFilter, Layer,
};

#[derive(Debug, Default, PartialEq, Eq)]
struct Options {
    http_tracing: bool,
    trace_to_conversation: bool,
    trace_file: Option<PathBuf>,
    research: Option<PathBuf>,
    no_telemetry: bool,
    capture_ai_failures: bool,
    capture_tool_evidence: bool,
    start_paused: bool,
}

fn parse_options(args: impl IntoIterator<Item = OsString>) -> anyhow::Result<Options> {
    let mut options = Options::default();
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        if arg == "--trace-http" {
            options.http_tracing = true;
        } else if arg == "--start-paused" {
            options.start_paused = true;
        } else if arg == "--no-telemetry" {
            options.no_telemetry = true;
        } else if arg == "--capture-ai-failures" {
            options.capture_ai_failures = true;
        } else if arg == "--capture-tool-evidence" {
            options.capture_tool_evidence = true;
        } else if arg == "--trace-to-conversation" {
            options.trace_to_conversation = true;
        } else if arg == "--trace-to-file" {
            if options.trace_file.is_some() {
                return Err(anyhow!("--trace-to-file may only be specified once"));
            }
            let path = args
                .next()
                .filter(|value| !value.is_empty() && !value.to_string_lossy().starts_with("--"))
                .ok_or_else(|| anyhow!("--trace-to-file requires a file path"))?;
            options.trace_file = Some(path.into());
        } else if arg == "--research" {
            if options.research.is_some() {
                return Err(anyhow!("--research may only be specified once"));
            }
            let path = args
                .next()
                .filter(|value| !value.is_empty() && !value.to_string_lossy().starts_with("--"))
                .ok_or_else(|| anyhow!("--research requires a base directory path"))?;
            options.research = Some(path.into());
        } else {
            return Err(anyhow!("Invalid argument: {}", arg.to_string_lossy()));
        }
    }
    Ok(options)
}

fn open_trace_file(path: &Path) -> anyhow::Result<File> {
    File::create(path).with_context(|| format!("Could not open trace file {}", path.display()))
}

fn file_trace_layer<S>(file: File, filter: EnvFilter) -> impl Layer<S>
where
    S: tracing::Subscriber + for<'a> LookupSpan<'a>,
{
    tracing_subscriber::fmt::layer()
        .with_writer(Mutex::new(file))
        .with_ansi(false)
        .with_target(true)
        .with_span_events(FmtSpan::NEW | FmtSpan::CLOSE)
        .with_filter(filter)
        .with_filter(tracing_subscriber::filter::filter_fn(|metadata| {
            metadata.target() != telemetry::TARGET
        }))
}

fn console_trace_layer<S, W>(writer: W) -> impl Layer<S>
where
    S: tracing::Subscriber + for<'a> LookupSpan<'a>,
    W: for<'a> MakeWriter<'a> + 'static,
{
    tracing_subscriber::fmt::layer()
        .with_writer(writer)
        .with_target(true)
        .with_span_events(FmtSpan::NEW | FmtSpan::CLOSE)
        .with_filter(tracing::level_filters::LevelFilter::WARN)
}

fn conversation_trace_layer<S>(
    enabled: bool,
    notifier: Notifier,
    filter: EnvFilter,
) -> Option<impl Layer<S>>
where
    S: tracing::Subscriber + for<'a> LookupSpan<'a>,
{
    enabled.then(|| UserEventLayer::new(notifier).with_filter(filter))
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let options = parse_options(std::env::args_os().skip(1))?;
    if options.capture_ai_failures {
        dfcompanion::diagnostics::enable_ai_failure_captures();
    }
    let http_address: SocketAddr = "127.0.0.1:3000".parse()?;
    // Reserve the single-instance endpoint before opening/pruning telemetry files.
    let http_listener = TcpListener::bind(http_address)
        .await
        .with_context(|| format!("Could not bind the localhost HTTP listener at {http_address}"))?;

    let (app, queue_rx) = CompanionApp::load_with_knowledge(options.research.clone())
        .map_err(std::io::Error::other)?;
    if options.capture_tool_evidence {
        app.inspection.enable_tool_capture();
    }
    if options.start_paused {
        app.set_paused(true);
    }
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    let trace_file = options
        .trace_file
        .as_deref()
        .map(open_trace_file)
        .transpose()?;
    let file_layer = trace_file.map(|file| file_trace_layer(file, filter.clone()));
    let fmt_layer = console_trace_layer(std::io::stdout);
    let user_event_layer = conversation_trace_layer(
        options.trace_to_conversation,
        app.notifier().clone(),
        filter,
    );
    let notifier = app.notifier().clone();
    let report = std::sync::Arc::new(move |message: &str| {
        eprintln!("{message}");
        notifier.notify(DisplayMessage::new(DisplayMessageKind::Warning, message));
    });
    let (telemetry_layer, _telemetry_guard) = if options.no_telemetry {
        (None, None)
    } else {
        let directory = dfcompanion::ai_config::project_dir()
            .data_local_dir()
            .join("telemetry");
        match telemetry::start(&directory, report.clone()) {
            Ok((layer, guard)) => (Some(layer), Some(guard)),
            Err(error) => {
                report(&format!("Companion telemetry is unavailable: {error}"));
                (None, None)
            }
        }
    };
    tracing_subscriber::registry()
        .with(telemetry_layer.map(|layer| {
            layer.with_filter(tracing_subscriber::filter::filter_fn(|metadata| {
                metadata.target() == telemetry::TARGET
            }))
        }))
        .with(file_layer)
        .with(fmt_layer)
        .with(user_event_layer)
        .init();
    tracing::info!(http_address = %http_address, "Starting DFCompanion");
    tracing::info!(target: telemetry::TARGET, telemetry = r#"{"event":"process_started"}"#);

    let worker = tokio::spawn(app.clone().run_companion_worker(queue_rx));
    let lifecycle_poller = tokio::spawn(app.clone().run_lifecycle_poller());
    let knowledge_watcher = tokio::spawn(app.clone().run_knowledge_watcher());
    let http_service = if options.http_tracing {
        web::with_request_tracing(web::router(app.clone()))
    } else {
        web::router(app.clone())
    };
    let http_server = axum::serve(http_listener, http_service);

    println!("DFCompanion web UI listening on http://{http_address}");

    let outcome = tokio::select! {
        result = http_server => match result {
            Ok(()) => {
                tracing::error!("HTTP server stopped unexpectedly");
                Ok(())
            }
            Err(error) => {
                tracing::error!(error = %error, "HTTP server stopped with an error");
                Err(error).map_err(|error| anyhow!("HTTP server stopped: {error:?}"))
            }
        },
        result = tokio::signal::ctrl_c() => {
            result?;
            tracing::info!("Shutdown requested");
            Ok(())
        },
    };
    worker.abort();
    lifecycle_poller.abort();
    knowledge_watcher.abort();
    tracing::info!(target: telemetry::TARGET, telemetry = r#"{"event":"process_stopping","in_flight_may_be_interrupted":true}"#);
    outcome
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{io::Write, sync::Arc};

    #[test]
    fn should_start_paused_when_requested() {
        let options = parse_options(["--start-paused"].into_iter().map(OsString::from)).unwrap();
        assert!(options.start_paused);
    }

    #[test]
    fn should_parse_telemetry_and_explicit_payload_capture_options() {
        let options = parse_options(
            [
                "--no-telemetry",
                "--capture-ai-failures",
                "--capture-tool-evidence",
            ]
            .into_iter()
            .map(OsString::from),
        )
        .unwrap();
        assert!(
            options.no_telemetry && options.capture_ai_failures && options.capture_tool_evidence
        );
    }

    #[test]
    fn should_parse_tracing_options() {
        let options = parse_options(
            [
                "--trace-http",
                "--trace-to-conversation",
                "--trace-to-file",
                "trace output.log",
            ]
            .into_iter()
            .map(OsString::from),
        )
        .unwrap();

        assert_eq!(
            options,
            Options {
                http_tracing: true,
                trace_to_conversation: true,
                trace_file: Some(PathBuf::from("trace output.log")),
                research: None,
                no_telemetry: false,
                capture_ai_failures: false,
                capture_tool_evidence: false,
                start_paused: false,
            }
        );
    }

    #[test]
    fn should_reject_missing_or_repeated_trace_file_paths() {
        for args in [
            vec!["--trace-to-file"],
            vec!["--trace-to-file", "--trace-http"],
            vec!["--trace-to-file", "a", "--trace-to-file", "b"],
            vec!["--trace-file", "a"],
        ] {
            assert!(parse_options(args.into_iter().map(OsString::from)).is_err());
        }
    }

    #[test]
    fn should_parse_research_base_directory_when_enabled() {
        let options = parse_options(
            ["--research", "research files"]
                .into_iter()
                .map(OsString::from),
        )
        .unwrap();
        assert_eq!(options.research, Some(PathBuf::from("research files")));
    }

    #[test]
    fn should_reject_invalid_research_options() {
        for args in [
            vec!["--research"],
            vec!["--research", "--trace-http"],
            vec!["--research", ""],
            vec!["--research", "a", "--research", "b"],
            vec!["--knowledge-candidates", "a"],
        ] {
            assert!(parse_options(args.into_iter().map(OsString::from)).is_err());
        }
    }

    #[derive(Clone)]
    struct Capture(Arc<Mutex<Vec<u8>>>);

    impl Write for Capture {
        fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().write(data)
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn should_filter_file_and_console_independently_when_environment_filter_is_debug() {
        let path = std::env::temp_dir().join(format!(
            "dfcompanion-tracing-test-{}.log",
            std::process::id()
        ));
        let mut existing = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .unwrap();
        existing.write_all(b"old content").unwrap();
        drop(existing);
        let file = open_trace_file(&path).unwrap();
        let capture = Capture(Arc::new(Mutex::new(Vec::new())));
        let captured = capture.clone();
        let filter = EnvFilter::new("debug");
        let subscriber = tracing_subscriber::registry()
            .with(file_trace_layer(file, filter))
            .with(console_trace_layer(move || capture.clone()));
        tracing::subscriber::with_default(subscriber, || {
            tracing::debug!("debug trace event");
            tracing::info!("info trace event");
            tracing::warn!("warning trace event");
            tracing::error!("error trace event");
        });

        let file_text = std::fs::read_to_string(&path).unwrap();
        let console_text = String::from_utf8(captured.0.lock().unwrap().clone()).unwrap();
        std::fs::remove_file(path).unwrap();

        assert!(file_text.contains("debug trace event"));
        assert!(file_text.contains("info trace event"));
        assert!(file_text.contains("warning trace event"));
        assert!(file_text.contains("error trace event"));
        assert!(!file_text.contains("old content"));
        assert!(!console_text.contains("debug trace event"));
        assert!(!console_text.contains("info trace event"));
        assert!(console_text.contains("warning trace event"));
        assert!(console_text.contains("error trace event"));
    }

    #[test]
    fn should_log_warnings_to_console_when_other_tracing_is_disabled() {
        let capture = Capture(Arc::new(Mutex::new(Vec::new())));
        let captured = capture.clone();
        let subscriber = tracing_subscriber::registry()
            .with(console_trace_layer(move || capture.clone()))
            .with(conversation_trace_layer(
                true,
                Notifier::new(dfcompanion::notifications::NotificationHistory::new()),
                EnvFilter::new("off"),
            ));
        tracing::subscriber::with_default(subscriber, || {
            tracing::warn!("visible warning");
        });

        let output = String::from_utf8(captured.0.lock().unwrap().clone()).unwrap();
        assert!(output.contains("visible warning"));
    }

    #[test]
    fn should_not_enqueue_tracing_when_conversation_tracing_is_disabled() {
        let history = dfcompanion::notifications::NotificationHistory::new();
        let subscriber = tracing_subscriber::registry().with(conversation_trace_layer(
            false,
            Notifier::new(history.clone()),
            EnvFilter::new("debug"),
        ));
        tracing::subscriber::with_default(subscriber, || {
            tracing::warn!("conversation warning");
        });

        assert!(history.subscribe_from(None).backlog.is_empty());
    }

    #[test]
    fn should_enqueue_only_matching_events_when_conversation_tracing_is_enabled() {
        let history = dfcompanion::notifications::NotificationHistory::new();
        let subscriber = tracing_subscriber::registry().with(conversation_trace_layer(
            true,
            Notifier::new(history.clone()),
            EnvFilter::new("info,dfcompanion::ai=debug"),
        ));
        tracing::subscriber::with_default(subscriber, || {
            tracing::debug!(target: "dfcompanion::ai", "provider diagnostic");
            tracing::debug!(target: "other", "filtered");
        });

        let backlog = history.subscribe_from(None).backlog;
        assert_eq!(backlog.len(), 1);
        assert_eq!(
            backlog[0].1.kind,
            dfcompanion::notifications::DisplayMessageKind::Tracing
        );
        assert_eq!(backlog[0].1.text, "DEBUG: provider diagnostic");
    }
}
