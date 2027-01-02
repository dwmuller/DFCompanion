use std::{
    ffi::OsString,
    fs::{self, File, OpenOptions},
    num::NonZeroU16,
    path::{Path, PathBuf},
    sync::Mutex,
    time::Duration,
};

use anyhow::{anyhow, Context};
use dfcompanion::{
    app::CompanionApp,
    notifications::{DisplayMessage, DisplayMessageKind, Notifier},
    telemetry,
    user_events::UserEventLayer,
    web,
};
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
    read_only: bool,
    port: Option<NonZeroU16>,
    /// Skip native window creation; use a browser instead. Required on systems
    /// without WebView2 and for the VS Code debugging workflow.
    no_window: bool,
    help: bool,
}

const HELP: &str = "\
Usage: dfcompanion [OPTIONS]

  --port <PORT>             HTTP port on 127.0.0.1 (default: OS-assigned)
  --no-window               Run without a native window; open a browser manually
  --read-only               Do not save fortress or configuration changes; disable telemetry
  --start-paused            Start with AI processing paused
  --research <DIRECTORY>    Load and watch articles (read-only requires existing articles directory)
  --no-telemetry            Disable disk telemetry
  --capture-ai-failures     Save diagnostic AI failure captures (not with --read-only)
  --capture-tool-evidence   Retain bounded tool evidence in memory
  --trace-http              Enable HTTP request tracing
  --trace-to-conversation   Show tracing in the conversation
  --trace-to-file <PATH>    Overwrite a trace file (not with --read-only)
  --help                    Show this help
";

fn parse_options(args: impl IntoIterator<Item = OsString>) -> anyhow::Result<Options> {
    let mut options = Options::default();
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        if arg == "--help" {
            options.help = true;
        } else if arg == "--read-only" {
            options.read_only = true;
        } else if arg == "--port" {
            if options.port.is_some() {
                return Err(anyhow!("--port may only be specified once"));
            }
            let value = args
                .next()
                .ok_or_else(|| anyhow!("--port requires a number from 1 to 65535"))?;
            options.port = Some(
                value
                    .to_str()
                    .ok_or_else(|| anyhow!("--port requires a number from 1 to 65535"))?
                    .parse::<NonZeroU16>()
                    .map_err(|_| anyhow!("--port requires a number from 1 to 65535"))?,
            );
        } else if arg == "--trace-http" {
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
        } else if arg == "--no-window" {
            options.no_window = true;
        } else {
            return Err(anyhow!("Invalid argument: {}", arg.to_string_lossy()));
        }
    }
    if options.read_only && options.capture_ai_failures {
        return Err(anyhow!(
            "--capture-ai-failures cannot be used with --read-only"
        ));
    }
    if options.read_only && options.trace_file.is_some() {
        return Err(anyhow!("--trace-to-file cannot be used with --read-only"));
    }
    Ok(options)
}

fn acquire_writer_lock() -> anyhow::Result<File> {
    let directory = dfcompanion::ai_config::project_dir()
        .config_local_dir()
        .to_owned();
    fs::create_dir_all(&directory).context("Could not create the configuration directory")?;
    acquire_writer_lock_at(&directory.join("writer.lock"))
}

fn acquire_writer_lock_at(path: &Path) -> anyhow::Result<File> {
    let lock = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)
        .context("Could not open the writer lock")?;
    lock.try_lock()
        .context("Another writable DFCompanion instance may be running")?;
    Ok(lock)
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

fn main() -> anyhow::Result<()> {
    let options = parse_options(std::env::args_os().skip(1))?;
    if options.help {
        print!("{HELP}");
        return Ok(());
    }

    let _writer_lock = if options.read_only {
        None
    } else {
        Some(acquire_writer_lock()?)
    };

    if options.capture_ai_failures {
        dfcompanion::diagnostics::enable_ai_failure_captures();
    }

    // Extract fields used after the partial move of `options.research`.
    let port = options.port;
    let http_tracing = options.http_tracing;
    let no_window = options.no_window;

    let app =
        CompanionApp::load(options.research, options.read_only).map_err(std::io::Error::other)?;
    if options.capture_tool_evidence {
        app.enable_tool_evidence();
    }
    if options.start_paused {
        app.set_paused(true);
    }

    // Set up tracing before starting the runtime.
    // At debug level keyring logs the vault's user names, which hold provider names.
    let filter = EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| EnvFilter::new("info"))
        .add_directive("keyring=info".parse().expect("valid filter directive"));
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
    let (telemetry_layer, _telemetry_guard) = if options.no_telemetry || options.read_only {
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

    // Build the Tokio runtime with worker threads. The main thread stays free
    // for the winit event loop, which requires it on Windows.
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .context("Could not build the Tokio runtime")?;

    // Phase 1: start the HTTP server and spawn background workers. block_on
    // only drives the async bind + serve setup; the workers keep running on
    // the runtime's threads after block_on returns.
    let startup = rt.block_on(start_backend(app.clone(), port, http_tracing));
    let outcome = match startup {
        Err(e) => Err(e),
        Ok((http_handle, url)) => {
            // Phase 2: run the UI. On Windows this hands the main thread to
            // the winit event loop until the window closes; headless mode
            // blocks on Ctrl-C instead.
            let window_result = run_ui(app.clone(), url, no_window, &rt);

            // Phase 3: shut down the backend regardless of how the UI ended.
            app.initiate_shutdown();
            let _ = rt.block_on(http_handle.shutdown());
            window_result
        }
    };

    if outcome.is_ok() {
        tracing::info!(
            target: telemetry::TARGET,
            telemetry = r#"{"event":"process_stopping","in_flight_may_be_interrupted":true}"#
        );
    }

    // Bounded shutdown: give in-flight blocking tasks (e.g. budget saves)
    // up to 10 seconds to complete before the runtime is dropped.
    rt.shutdown_timeout(Duration::from_secs(10));

    // `_telemetry_guard` drops here, flushing the telemetry writer thread.
    outcome
}

/// Binds the HTTP listener, starts the server task, and spawns background
/// workers. Returns the server handle and the listening URL. Runs entirely
/// on the Tokio runtime — do not call this on the main thread after phase 2.
async fn start_backend(
    app: std::sync::Arc<CompanionApp>,
    port: Option<NonZeroU16>,
    http_tracing: bool,
) -> anyhow::Result<(web::HttpServerHandle, String)> {
    let (http_addr, http_handle) = web::start_http_server(app.clone(), port, http_tracing).await?;

    tracing::info!(http_address = %http_addr, "Starting DFCompanion");
    tracing::info!(target: telemetry::TARGET, telemetry = r#"{"event":"process_started"}"#);

    tokio::spawn(app.clone().run_companion_worker());
    tokio::spawn(app.clone().run_lifecycle_poller());
    tokio::spawn(app.clone().run_knowledge_watcher());

    Ok((http_handle, format!("http://{http_addr}")))
}

/// Runs the UI on the calling (main) thread until shutdown is requested.
/// On Windows this opens the native window; otherwise blocks on Ctrl-C.
fn run_ui(
    app: std::sync::Arc<CompanionApp>,
    url: String,
    no_window: bool,
    runtime: &tokio::runtime::Runtime,
) -> anyhow::Result<()> {
    #[cfg(windows)]
    if !no_window {
        println!("DFCompanion opening at {url}");
        return run_window_on_main(app, url);
    }
    let _ = no_window;
    println!("DFCompanion web UI listening on {url}");
    // Headless: park the main thread until Ctrl-C or a shutdown signal. The
    // main thread is outside the runtime here, so use the runtime directly
    // rather than `Handle::current()`.
    let mut shutdown = app.shutdown_requested();
    runtime.block_on(async {
        tokio::select! {
            result = tokio::signal::ctrl_c() => {
                result.context("Could not listen for Ctrl-C")?;
                tracing::info!("Shutdown requested via Ctrl-C");
                Ok(())
            },
            _ = shutdown.wait_for(|v| *v) => {
                tracing::info!("Shutdown requested");
                Ok(())
            },
        }
    })
}

/// Runs the native window event loop on the calling (main) thread and returns
/// when the window is closed. Reports WebView2 failures via a native dialog.
#[cfg(windows)]
fn run_window_on_main(app: std::sync::Arc<CompanionApp>, url: String) -> anyhow::Result<()> {
    use dfcompanion::app::WindowPlacement;
    use dfcompanion_window::{run_window, show_native_error, Placement, WindowConfig, WindowError};

    let shutdown_rx = app.shutdown_requested();
    let config = WindowConfig {
        url,
        title: "DFCompanion".to_owned(),
        settings_placement: app.settings_window_placement().map(|placement| Placement {
            x: placement.x,
            y: placement.y,
            width: placement.width,
            height: placement.height,
        }),
        on_settings_placement: Box::new({
            let app = app.clone();
            move |placement: Placement| {
                app.remember_settings_window(WindowPlacement {
                    x: placement.x,
                    y: placement.y,
                    width: placement.width,
                    height: placement.height,
                });
            }
        }),
    };
    let mut proxy_out = None;
    let result = run_window(config, shutdown_rx, &mut proxy_out);

    match result {
        Ok(()) => {
            tracing::info!("Window closed normally");
            Ok(())
        }
        Err(WindowError::WebViewInit { message }) => {
            tracing::error!("WebView2 initialization failed: {message}");
            show_native_error(
                "DFCompanion – WebView2 Error",
                &format!(
                    "DFCompanion could not initialize the WebView2 component.\n\n\
                     Error detail: {message}\n\n\
                     Microsoft Edge WebView2 Runtime may need to be installed, updated, or repaired.\n\n\
                     Download the free Evergreen Runtime from:\n\
                     https://developer.microsoft.com/en-us/microsoft-edge/webview2/"
                ),
            );
            Err(anyhow!("WebView2 initialization failed: {message}"))
        }
        Err(WindowError::EventLoop { message }) => {
            tracing::error!("Event loop error: {message}");
            Err(anyhow!("Window event loop error: {message}"))
        }
    }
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
                read_only: false,
                port: None,
                no_window: false,
                help: false,
            }
        );
    }

    #[test]
    fn should_parse_read_only_and_nondefault_port() {
        let options = parse_options(
            ["--read-only", "--port", "3001"]
                .into_iter()
                .map(OsString::from),
        )
        .unwrap();
        assert!(options.read_only);
        assert_eq!(options.port.unwrap().get(), 3001);
    }

    #[test]
    fn should_accept_port_boundaries_and_help() {
        for port in ["1", "65535"] {
            let options =
                parse_options(["--port", port, "--help"].into_iter().map(OsString::from)).unwrap();
            assert!(options.help);
            assert_eq!(options.port.unwrap().get().to_string(), port);
        }
    }

    #[test]
    fn should_reject_invalid_ports_and_conflicting_read_only_options() {
        for args in [
            vec!["--port"],
            vec!["--port", "0"],
            vec!["--port", "65536"],
            vec!["--port", "abc"],
            vec!["--port", "1", "--port", "2"],
            vec!["--read-only", "--capture-ai-failures"],
            vec!["--capture-ai-failures", "--read-only"],
            vec!["--read-only", "--trace-to-file", "trace.log"],
            vec!["--trace-to-file", "trace.log", "--read-only"],
        ] {
            assert!(parse_options(args.into_iter().map(OsString::from)).is_err());
        }
    }

    #[test]
    fn should_allow_only_one_writer_and_release_lock_on_drop() {
        let path =
            std::env::temp_dir().join(format!("dfcompanion-writer-{}.lock", rand::random::<u64>()));
        let lock = acquire_writer_lock_at(&path).unwrap();
        assert!(acquire_writer_lock_at(&path).is_err());
        drop(lock);
        drop(acquire_writer_lock_at(&path).unwrap());
        std::fs::remove_file(path).unwrap();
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
    fn should_parse_no_window_flag() {
        let options = parse_options(["--no-window"].into_iter().map(OsString::from)).unwrap();
        assert!(options.no_window);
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
            backlog[0].1.kind(),
            dfcompanion::notifications::DisplayMessageKind::Tracing
        );
        assert_eq!(backlog[0].1.explicit_text(), "DEBUG: provider diagnostic");
    }
}
