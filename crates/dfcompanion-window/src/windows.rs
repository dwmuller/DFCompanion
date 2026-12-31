//! Windows-specific window implementation using Wry + WinIT.

use std::collections::HashMap;
use std::sync::mpsc;

use winit::{
    application::ApplicationHandler,
    dpi::LogicalSize,
    event::WindowEvent,
    event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy},
    window::{Window, WindowId},
};
use wry::{NewWindowResponse, WebView, WebViewBuilder};

/// Configuration for the main native window.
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

/// A native window with its WebView, tracked by [`WindowId`].
struct WebViewEntry {
    window: Window,
    webview: WebView,
}

/// Commands the main thread's event loop can receive from background threads.
#[derive(Debug)]
enum WindowCommand {
    /// Backend has encountered a fatal error; shut down immediately.
    FatalBackendError { message: String },
    /// Normal shutdown requested by the backend (e.g. the backend task ended).
    Shutdown,
    /// A link asked for a new window; open (or focus) a DFCompanion window.
    OpenReference { url: String, title: String },
}

/// Internal application state for the winit event handler.
struct App {
    /// The loopback origin all in-app pages share, used for navigation checks.
    origin: String,
    /// Sends `WindowCommand`s from WebView callbacks back to this event loop.
    proxy: EventLoopProxy<WindowCommand>,
    /// Receives a shutdown signal from the Tokio side.
    shutdown_rx: tokio::sync::watch::Receiver<bool>,
    /// The main chat window; closing it shuts down the whole application.
    main_window_id: Option<WindowId>,
    /// Every live window, main or reference.
    entries: HashMap<WindowId, WebViewEntry>,
    /// Reference windows by the URL they were opened on, so choosing a Help
    /// item again brings the existing window to the front instead of stacking.
    reference_windows: HashMap<String, WindowId>,
    /// Sends the WebView init result back to `run_window`.
    init_result_tx: Option<mpsc::SyncSender<Result<(), WindowError>>>,
    /// Whether we have already initiated shutdown (avoids double-send).
    shutting_down: bool,
    /// A fatal error message to surface after the event loop exits.
    fatal_error: Option<String>,
}

impl ApplicationHandler<WindowCommand> for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        // Create the main window on first resume.
        if self.main_window_id.is_some() {
            return;
        }
        let window = match self.create_window(event_loop, &self.origin, "DFCompanion") {
            Ok(window) => window,
            Err(error) => {
                let msg = error.to_string();
                if let Some(tx) = self.init_result_tx.take() {
                    let _ = tx.send(Err(WindowError::EventLoop { message: msg }));
                }
                event_loop.exit();
                return;
            }
        };
        let id = window.window.id();
        self.entries.insert(id, window);
        self.main_window_id = Some(id);

        // Send the init result back to run_window. The webview was built as
        // part of `create_window`, so a reachable entry means success.
        if let Some(tx) = self.init_result_tx.take() {
            let _ = tx.send(Ok(()));
        }
    }

    fn window_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        window_id: WindowId,
        event: WindowEvent,
    ) {
        match event {
            WindowEvent::CloseRequested => {
                if Some(window_id) == self.main_window_id {
                    tracing::info!("Main window closed; initiating shutdown");
                    self.begin_shutdown(event_loop);
                } else {
                    // A reference window is disposable; the app keeps running.
                    self.entries.remove(&window_id);
                    self.reference_windows.retain(|_, id| *id != window_id);
                }
            }
            WindowEvent::Resized(size) => {
                // Keep the WebView in sync with the window's new physical size.
                if let Some(entry) = self.entries.get(&window_id) {
                    let _ = entry.webview.set_bounds(wry::Rect {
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
            WindowCommand::OpenReference { url, title } => {
                if let Some(id) = self.reference_windows.get(&url) {
                    if let Some(entry) = self.entries.get(id) {
                        tracing::debug!("Focusing existing reference window for {url}");
                        entry.window.focus_window();
                        return;
                    }
                }
                match self.create_window(event_loop, &url, &title) {
                    Ok(window) => {
                        let id = window.window.id();
                        self.entries.insert(id, window);
                        self.reference_windows.insert(url, id);
                    }
                    Err(error) => {
                        tracing::error!("Could not open reference window for {url}: {error}");
                    }
                }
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

    /// Creates a window and its WebView, returning the entry. Must run on the
    /// event loop thread (`resumed` or `user_event`).
    fn create_window(
        &self,
        event_loop: &ActiveEventLoop,
        url: &str,
        title: &str,
    ) -> Result<WebViewEntry, String> {
        let attrs = Window::default_attributes()
            .with_title(title)
            .with_inner_size(LogicalSize::new(1200u32, 800u32))
            .with_min_inner_size(LogicalSize::new(640u32, 480u32));
        let window = event_loop
            .create_window(attrs)
            .map_err(|e| format!("Could not create window: {e}"))?;
        set_window_icon(&window);
        let webview = self
            .build_webview(&window, url)
            .map_err(|e| format!("Could not initialize WebView2: {e}"))?;
        Ok(WebViewEntry { window, webview })
    }

    /// Builds a WebView that stays on the application's own origin and routes
    /// new-window requests back through the event loop.
    fn build_webview(&self, window: &Window, url: &str) -> Result<WebView, wry::Error> {
        let origin = self.origin.clone();
        let proxy = self.proxy.clone();
        let nav_origin = origin.clone();
        WebViewBuilder::new()
            .with_url(url)
            .with_back_forward_navigation_gestures(false)
            // Restrict navigation to the DFC loopback origin.
            .with_navigation_handler(move |nav_url| {
                let allowed = is_same_origin(&nav_url, &nav_origin);
                if !allowed {
                    tracing::warn!("Blocked navigation away from the application");
                }
                allowed
            })
            // A link that asks for a new window (`target="_blank"`) opens a
            // DFCompanion window for the app's own pages and the default
            // browser for anything else; this window never opens another.
            .with_new_window_req_handler(move |link, _| {
                if is_same_origin(&link, &origin) {
                    let title = reference_window_title(&link);
                    let _ = proxy.send_event(WindowCommand::OpenReference { url: link, title });
                } else if is_web_url(&link) {
                    open_in_browser(&link);
                } else {
                    tracing::warn!("Ignored a new-window request for a non-web address");
                }
                NewWindowResponse::Deny
            })
            .build(window)
    }
}

/// Whether `url` belongs to `origin` (scheme, host and port, with no trailing
/// slash). A plain prefix test would also accept look-alike hosts.
fn is_same_origin(url: &str, origin: &str) -> bool {
    url.strip_prefix(origin)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with(['/', '?', '#']))
}

/// A display title for a reference window, from the path of a same-origin URL.
fn reference_window_title(url: &str) -> String {
    let path = url.split('?').next().unwrap_or(url).trim_end_matches('/');
    match path.rsplit('/').next() {
        Some("knowledge") => "Game knowledge".to_owned(),
        Some("licenses") => "Third-party licenses".to_owned(),
        _ => "DFCompanion".to_owned(),
    }
}

/// Only web addresses are handed to Windows, which would otherwise also run
/// programs and protocol handlers named by a link.
fn is_web_url(url: &str) -> bool {
    url.starts_with("http://") || url.starts_with("https://")
}

/// Opens a web address in the user's default browser.
fn open_in_browser(url: &str) {
    use windows_sys::Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL};

    let operation = to_wide_null("open");
    let url = to_wide_null(url);
    // SAFETY: both strings are null-terminated and outlive the call; the other
    // pointer arguments are optional.
    let result = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            operation.as_ptr(),
            url.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            SW_SHOWNORMAL,
        )
    };
    // Values of 32 or less report failure.
    if result as isize <= 32 {
        tracing::warn!("Could not open a link in the default browser");
    }
}

fn to_wide_null(s: &str) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    std::ffi::OsStr::new(s)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

/// Display a native Windows error dialog using `MessageBoxW`. This function
/// does not depend on WebView2 and may be called even when WebView2 is absent.
pub fn show_native_error(title: &str, message: &str) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONERROR, MB_OK};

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

    let origin = config.url.trim_end_matches('/').to_owned();

    // Channel used to relay the init result back from the event-loop thread.
    let (init_tx, init_rx) = mpsc::sync_channel::<Result<(), WindowError>>(1);

    let mut app = App {
        origin,
        proxy,
        shutdown_rx,
        main_window_id: None,
        entries: HashMap::new(),
        reference_windows: HashMap::new(),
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
    fn should_reject_other_hosts_and_ports_when_checking_the_origin() {
        let origin = "http://127.0.0.1:3000";

        assert!(is_same_origin("http://127.0.0.1:3000/about", origin));
        assert!(!is_same_origin("http://127.0.0.1:30001/", origin));
        assert!(!is_same_origin(
            "http://127.0.0.1:3000.example.com/",
            origin
        ));
        assert!(!is_same_origin(
            "http://127.0.0.1:3000@example.com/",
            origin
        ));
    }

    #[test]
    fn should_accept_only_web_addresses_when_opening_links() {
        assert!(is_web_url("https://dwarffortresswiki.org/"));
        assert!(!is_web_url("file:///C:/Windows/System32/calc.exe"));
        assert!(!is_web_url("ms-settings:"));
    }

    #[test]
    fn should_name_reference_windows_from_their_path() {
        assert_eq!(
            reference_window_title("http://127.0.0.1:3000/knowledge"),
            "Game knowledge"
        );
        assert_eq!(
            reference_window_title("http://127.0.0.1:3000/licenses"),
            "Third-party licenses"
        );
        assert_eq!(
            reference_window_title("http://127.0.0.1:3000/"),
            "DFCompanion"
        );
    }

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
