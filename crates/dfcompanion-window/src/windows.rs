//! Windows-specific window implementation using Wry + WinIT.

use std::sync::mpsc;

use winit::{
    application::ApplicationHandler,
    dpi::LogicalSize,
    event::WindowEvent,
    event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy},
    window::{Window, WindowId},
};
use wry::WebViewBuilder;

/// Configuration for the native window.
pub struct WindowConfig {
    pub url: String,
    pub title: String,
}

/// Errors returned by window operations.
#[derive(Debug)]
pub enum WindowError {
    /// The WebView2 runtime failed to initialize. The inner message contains
    /// diagnostic detail from Wry. This may indicate that WebView2 is missing,
    /// outdated, or corrupted.
    WebViewInit { message: String },
    /// The event loop could not be created.
    EventLoop { message: String },
}

impl std::fmt::Display for WindowError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            WindowError::WebViewInit { message } => {
                write!(f, "WebView2 initialization failed: {message}")
            }
            WindowError::EventLoop { message } => {
                write!(f, "Event loop error: {message}")
            }
        }
    }
}

type WebViewFactory = Box<dyn FnOnce(&Window) -> Result<wry::WebView, wry::Error> + Send>;

/// Commands the main thread's event loop can receive from background threads.
#[derive(Debug)]
enum WindowCommand {
    /// Backend has encountered a fatal error; shut down immediately.
    FatalBackendError { message: String },
    /// Normal shutdown requested by the backend (e.g. the backend task ended).
    Shutdown,
}

/// Internal application state for the winit event handler.
struct App {
    config: WindowConfig,
    /// Receives a shutdown signal from the Tokio side.
    shutdown_rx: tokio::sync::watch::Receiver<bool>,
    /// Called exactly once in `resumed` to build the WebView.
    webview_factory: Option<WebViewFactory>,
    window: Option<Window>,
    webview: Option<wry::WebView>,
    /// Sends the WebView init result back to `run_window`.
    init_result_tx: Option<mpsc::SyncSender<Result<(), WindowError>>>,
    /// Whether we have already initiated shutdown (avoids double-send).
    shutting_down: bool,
    /// A fatal error message to surface after the event loop exits.
    fatal_error: Option<String>,
}

impl ApplicationHandler<WindowCommand> for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        // Create the window on first resume.
        if self.window.is_some() {
            return;
        }
        let attrs = Window::default_attributes()
            .with_title(&self.config.title)
            .with_inner_size(LogicalSize::new(1200u32, 800u32))
            .with_min_inner_size(LogicalSize::new(640u32, 480u32));
        let window = match event_loop.create_window(attrs) {
            Ok(w) => w,
            Err(e) => {
                let msg = format!("Could not create window: {e}");
                if let Some(tx) = self.init_result_tx.take() {
                    let _ = tx.send(Err(WindowError::EventLoop { message: msg }));
                }
                event_loop.exit();
                return;
            }
        };
        set_window_icon(&window);

        // Build the WebView. The factory is consumed exactly once.
        let Some(factory) = self.webview_factory.take() else {
            // Already consumed (shouldn't happen since window.is_some() guards above).
            return;
        };

        let webview_result = factory(&window);
        self.window = Some(window);

        match webview_result {
            Ok(webview) => {
                self.webview = Some(webview);
                if let Some(tx) = self.init_result_tx.take() {
                    let _ = tx.send(Ok(()));
                }
            }
            Err(e) => {
                let msg = e.to_string();
                tracing::error!("WebView2 initialization failed: {msg}");
                if let Some(tx) = self.init_result_tx.take() {
                    let _ = tx.send(Err(WindowError::WebViewInit { message: msg }));
                }
                event_loop.exit();
            }
        }
    }

    fn window_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        _window_id: WindowId,
        event: WindowEvent,
    ) {
        match event {
            WindowEvent::CloseRequested => {
                tracing::info!("Window closed; initiating shutdown");
                self.begin_shutdown(event_loop);
            }
            WindowEvent::Resized(size) => {
                // Keep the WebView in sync with the window's new physical size.
                if let Some(webview) = &self.webview {
                    let _ = webview.set_bounds(wry::Rect {
                        position: wry::dpi::PhysicalPosition::new(0, 0).into(),
                        size: wry::dpi::PhysicalSize::new(size.width, size.height).into(),
                    });
                }
            }
            _ => {}
        }
    }

    fn user_event(&mut self, event_loop: &ActiveEventLoop, event: WindowCommand) {
        match event {
            WindowCommand::Shutdown => {
                tracing::info!("Backend requested shutdown");
                self.begin_shutdown(event_loop);
            }
            WindowCommand::FatalBackendError { message } => {
                tracing::error!("Fatal backend error: {message}");
                self.fatal_error = Some(message);
                self.begin_shutdown(event_loop);
            }
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        // Poll the shutdown watch channel on every iteration so that a backend
        // shutdown initiated via `app.initiate_shutdown()` closes the window.
        if !self.shutting_down && *self.shutdown_rx.borrow() {
            tracing::info!("Shutdown signal received; closing window");
            self.begin_shutdown(event_loop);
        }
    }
}

impl App {
    fn begin_shutdown(&mut self, event_loop: &ActiveEventLoop) {
        if !self.shutting_down {
            self.shutting_down = true;
            event_loop.exit();
        }
    }
}

/// Display a native Windows error dialog using `MessageBoxW`. This function
/// does not depend on WebView2 and may be called even when WebView2 is absent.
pub fn show_native_error(title: &str, message: &str) {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONERROR, MB_OK};

    fn to_wide_null(s: &str) -> Vec<u16> {
        OsStr::new(s)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect()
    }

    let title_wide = to_wide_null(title);
    let message_wide = to_wide_null(message);
    unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            message_wide.as_ptr(),
            title_wide.as_ptr(),
            MB_OK | MB_ICONERROR,
        );
    }
}

/// Run the native window event loop on the calling thread (which must be the
/// main thread). Blocks until the window is closed or a shutdown command is
/// received. Returns `Ok(())` on normal closure, or `Err` if the WebView
/// failed to initialize.
///
/// `shutdown_rx` should be a receiver from `CompanionApp::shutdown_requested()`.
/// When its value becomes `true` the window closes and the event loop exits.
///
/// On WebView initialization failure, logs the underlying error and returns
/// `Err(WindowError::WebViewInit { .. })`. The caller is responsible for
/// displaying an appropriate error dialog via [`show_native_error`] and
/// terminating cleanly.
pub fn run_window(
    config: WindowConfig,
    shutdown_rx: tokio::sync::watch::Receiver<bool>,
    proxy_out: &mut Option<WindowProxy>,
) -> Result<(), WindowError> {
    let event_loop = EventLoop::<WindowCommand>::with_user_event()
        .build()
        .map_err(|e| WindowError::EventLoop {
            message: e.to_string(),
        })?;

    // The proxy is Send + Clone; give it to the caller so the backend can send
    // shutdown commands from Tokio tasks.
    let proxy = event_loop.create_proxy();
    *proxy_out = Some(WindowProxy {
        inner: proxy.clone(),
    });

    let url = config.url.clone();
    let webview_factory: WebViewFactory = Box::new(move |window| {
        WebViewBuilder::new()
            .with_url(&url)
            .with_back_forward_navigation_gestures(false)
            // Restrict navigation to the DFC loopback origin.
            .with_navigation_handler(move |nav_url| {
                let allowed = nav_url.starts_with("http://127.0.0.1")
                    || nav_url.starts_with("https://127.0.0.1");
                if !allowed {
                    tracing::warn!("Blocked navigation to external URL: {nav_url}");
                }
                allowed
            })
            .build(window)
    });

    // Channel used to relay the init result back from the event-loop thread.
    let (init_tx, init_rx) = mpsc::sync_channel::<Result<(), WindowError>>(1);

    let mut app = App {
        config,
        shutdown_rx,
        webview_factory: Some(webview_factory),
        window: None,
        webview: None,
        init_result_tx: Some(init_tx),
        shutting_down: false,
        fatal_error: None,
    };

    event_loop.set_control_flow(ControlFlow::Poll);
    event_loop
        .run_app(&mut app)
        .map_err(|e| WindowError::EventLoop {
            message: e.to_string(),
        })?;

    // The event loop exited. Surface any init failure that was sent before
    // `run_app` returned (e.g. if the loop exited before resumed() ran).
    if let Ok(result) = init_rx.try_recv() {
        return result;
    }

    if let Some(msg) = app.fatal_error {
        return Err(WindowError::WebViewInit { message: msg });
    }

    Ok(())
}

/// A handle for sending lifecycle commands to the window event loop from
/// background threads. `Clone + Send`.
#[derive(Clone)]
pub struct WindowProxy {
    inner: EventLoopProxy<WindowCommand>,
}

impl WindowProxy {
    /// Ask the window to close and begin shutdown. Safe to call from any thread.
    pub fn request_shutdown(&self) {
        let _ = self.inner.send_event(WindowCommand::Shutdown);
    }

    /// Report a fatal backend error to the window; the window will close.
    pub fn report_fatal_error(&self, message: impl Into<String>) {
        let _ = self.inner.send_event(WindowCommand::FatalBackendError {
            message: message.into(),
        });
    }
}

/// Set the window icon from the RGBA bytes pre-decoded by the build script.
/// Logs a warning on failure rather than panicking.
fn set_window_icon(window: &Window) {
    // Raw RGBA bytes for the 32×32 icon, written to OUT_DIR by build.rs.
    const ICON_RGBA: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/icon-32.rgba"));
    match winit::window::Icon::from_rgba(ICON_RGBA.to_vec(), 32, 32) {
        Ok(icon) => window.set_window_icon(Some(icon)),
        Err(e) => tracing::warn!("Could not create application icon: {e}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn window_error_display_includes_message() {
        let err = WindowError::WebViewInit {
            message: "runtime missing".to_owned(),
        };
        assert!(err.to_string().contains("runtime missing"));

        let err = WindowError::EventLoop {
            message: "loop failed".to_owned(),
        };
        assert!(err.to_string().contains("loop failed"));
    }
}
