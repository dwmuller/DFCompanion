//! Windows-specific window implementation using Wry + WinIT.

use std::collections::HashMap;
use std::sync::mpsc;

use winit::{
    application::ApplicationHandler,
    dpi::{LogicalSize, PhysicalPosition, PhysicalSize},
    event::WindowEvent,
    event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy},
    window::{Window, WindowId},
};
use wry::{NewWindowResponse, WebView, WebViewBuilder};

/// Configuration for the main native window.
pub struct WindowConfig {
    pub url: String,
    pub title: String,
    /// Where to open the Settings window; `None` lets Windows choose.
    pub settings_placement: Option<Placement>,
    /// Called with the Settings window's place when it closes.
    pub on_settings_placement: Box<dyn Fn(Placement)>,
}

/// A window's outer position and inner size, in physical pixels.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Placement {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

/// What the Settings page reports over the WebView's message channel.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum PageMessage {
    /// Whether there are unsaved edits.
    Dirty(bool),
    /// The page is done and its window may close.
    Close,
    /// The player chose to keep editing.
    Cancel,
}

impl PageMessage {
    fn parse(text: &str) -> Option<Self> {
        match text {
            "dirty:1" => Some(Self::Dirty(true)),
            "dirty:0" => Some(Self::Dirty(false)),
            "close" => Some(Self::Close),
            "cancel" => Some(Self::Cancel),
            _ => None,
        }
    }
}

/// The window whose closing is waiting for the player's answer.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Closing {
    Settings,
    /// The main window, which takes the Settings window with it.
    Application,
}

/// Tracks the Settings page's unsaved edits across close requests.
#[derive(Debug, Default)]
struct CloseState {
    dirty: bool,
    asked: Option<Closing>,
}

/// What the event loop should do about a close request or page message.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum CloseAction {
    /// Ask the page to prompt the player.
    Ask,
    /// A prompt is already showing; bring it to the front.
    Refocus,
    CloseSettings,
    Exit,
    Nothing,
}

impl CloseState {
    fn request(&mut self, closing: Closing) -> CloseAction {
        if !self.dirty {
            return match closing {
                Closing::Settings => CloseAction::CloseSettings,
                Closing::Application => CloseAction::Exit,
            };
        }
        match self.asked {
            None => {
                self.asked = Some(closing);
                CloseAction::Ask
            }
            Some(_) => {
                // A second request to leave the application still counts.
                if closing == Closing::Application {
                    self.asked = Some(closing);
                }
                CloseAction::Refocus
            }
        }
    }

    fn receive(&mut self, message: PageMessage) -> CloseAction {
        match message {
            PageMessage::Dirty(dirty) => {
                self.dirty = dirty;
                CloseAction::Nothing
            }
            PageMessage::Cancel => {
                self.asked = None;
                CloseAction::Nothing
            }
            PageMessage::Close => match self.asked.take() {
                Some(Closing::Application) => CloseAction::Exit,
                _ => CloseAction::CloseSettings,
            },
        }
    }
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
    /// Open (or focus) the Settings window.
    OpenSettings { url: String },
    /// A message from a page, identified by its window.
    Page {
        window: WindowId,
        message: PageMessage,
    },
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
    settings_window: Option<WindowId>,
    close_state: CloseState,
    settings_placement: Option<Placement>,
    on_settings_placement: Box<dyn Fn(Placement)>,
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
        let window = match self.create_window(event_loop, &self.origin, "DFCompanion", None) {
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
                    let action = self.close_state.request(Closing::Application);
                    self.perform(event_loop, action);
                } else if Some(window_id) == self.settings_window {
                    let action = self.close_state.request(Closing::Settings);
                    self.perform(event_loop, action);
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
                        bring_to_front(entry);
                        return;
                    }
                }
                match self.create_window(event_loop, &url, &title, None) {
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
            WindowCommand::OpenSettings { url } => self.open_settings(event_loop, &url),
            WindowCommand::Page { window, message } => {
                // Only the Settings page may affect closing.
                if Some(window) == self.settings_window {
                    let action = self.close_state.receive(message);
                    self.perform(event_loop, action);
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
            self.remember_settings_placement();
            event_loop.exit();
        }
    }

    fn perform(&mut self, event_loop: &ActiveEventLoop, action: CloseAction) {
        match action {
            CloseAction::Ask => {
                let asked = self.focus_settings().is_some_and(|entry| {
                    entry
                        .webview
                        .evaluate_script("window.dfcRequestClose && window.dfcRequestClose()")
                        .is_ok()
                });
                if !asked {
                    // The page cannot be asked, so do not trap the player.
                    tracing::warn!("Could not ask the Settings page about unsaved edits");
                    self.close_state.dirty = false;
                    let closing = self.close_state.asked.take();
                    let action = self
                        .close_state
                        .request(closing.unwrap_or(Closing::Settings));
                    self.perform(event_loop, action);
                }
            }
            CloseAction::Refocus => {
                self.focus_settings();
            }
            CloseAction::CloseSettings => {
                self.remember_settings_placement();
                if let Some(id) = self.settings_window.take() {
                    self.entries.remove(&id);
                }
                self.close_state = CloseState::default();
            }
            CloseAction::Exit => {
                tracing::info!("Main window closed; initiating shutdown");
                self.begin_shutdown(event_loop);
            }
            CloseAction::Nothing => {}
        }
    }

    fn focus_settings(&self) -> Option<&WebViewEntry> {
        let entry = self.entries.get(&self.settings_window?)?;
        bring_to_front(entry);
        Some(entry)
    }

    fn open_settings(&mut self, event_loop: &ActiveEventLoop, url: &str) {
        if let Some(entry) = self.focus_settings() {
            if let Some(section) = url_section(url) {
                let _ = entry
                    .webview
                    .evaluate_script(&format!("location.hash = \"{section}\""));
            }
            return;
        }
        match self.create_window(
            event_loop,
            url,
            "DFCompanion Settings",
            self.settings_placement,
        ) {
            Ok(entry) => {
                let id = entry.window.id();
                self.entries.insert(id, entry);
                self.settings_window = Some(id);
                self.close_state = CloseState::default();
            }
            Err(error) => tracing::error!("Could not open the Settings window: {error}"),
        }
    }

    fn remember_settings_placement(&mut self) {
        let Some(entry) = self.settings_window.and_then(|id| self.entries.get(&id)) else {
            return;
        };
        // A minimized or maximized window has no place worth restoring.
        if entry.window.is_minimized() == Some(true) || entry.window.is_maximized() {
            return;
        }
        let Ok(position) = entry.window.outer_position() else {
            return;
        };
        let size = entry.window.inner_size();
        let placement = Placement {
            x: position.x,
            y: position.y,
            width: size.width,
            height: size.height,
        };
        self.settings_placement = Some(placement);
        (self.on_settings_placement)(placement);
    }

    /// Creates a window and its WebView, returning the entry. Must run on the
    /// event loop thread (`resumed` or `user_event`).
    fn create_window(
        &self,
        event_loop: &ActiveEventLoop,
        url: &str,
        title: &str,
        placement: Option<Placement>,
    ) -> Result<WebViewEntry, String> {
        let mut attrs = Window::default_attributes()
            .with_title(title)
            .with_inner_size(LogicalSize::new(1200u32, 800u32))
            .with_min_inner_size(LogicalSize::new(640u32, 480u32));
        if let Some(placement) = placement {
            attrs = attrs.with_inner_size(PhysicalSize::new(placement.width, placement.height));
            // A monitor may have gone since the window was last placed.
            let on_screen = event_loop.available_monitors().any(|monitor| {
                let origin = monitor.position();
                let size = monitor.size();
                is_within(
                    (placement.x, placement.y),
                    (origin.x, origin.y),
                    (size.width, size.height),
                )
            });
            if on_screen {
                attrs = attrs.with_position(PhysicalPosition::new(placement.x, placement.y));
            }
        }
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
        let message_proxy = self.proxy.clone();
        let message_origin = origin.clone();
        let window_id = window.id();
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
            .with_ipc_handler(move |request| {
                if !is_same_origin(&request.uri().to_string(), &message_origin) {
                    return;
                }
                if let Some(message) = PageMessage::parse(request.body()) {
                    let _ = message_proxy.send_event(WindowCommand::Page {
                        window: window_id,
                        message,
                    });
                }
            })
            // A link that asks for a new window (`target="_blank"`) opens a
            // DFCompanion window for the app's own pages and the default
            // browser for anything else; this window never opens another.
            .with_new_window_req_handler(move |link, _| {
                if is_same_origin(&link, &origin) && is_settings_url(&link) {
                    let _ = proxy.send_event(WindowCommand::OpenSettings { url: link });
                } else if is_same_origin(&link, &origin) {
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

fn url_path(url: &str) -> &str {
    url.split(['?', '#']).next().unwrap_or(url)
}

fn is_settings_url(url: &str) -> bool {
    url_path(url).ends_with("/settings")
}

/// The page section named by a URL fragment, limited to plain names so it can
/// be placed in a script.
fn url_section(url: &str) -> Option<&str> {
    let section = url.split_once('#')?.1;
    (!section.is_empty()
        && section
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-'))
    .then_some(section)
}

/// Whether a window's top-left corner would be visibly inside a monitor.
fn is_within(point: (i32, i32), origin: (i32, i32), size: (u32, u32)) -> bool {
    // Windows reports a window's invisible resize border just outside.
    const SLACK: i64 = 16;
    let axis = |point: i32, origin: i32, size: u32| {
        let (point, origin) = (i64::from(point), i64::from(origin));
        point >= origin - SLACK && point < origin + i64::from(size) - SLACK
    };
    axis(point.0, origin.0, size.0) && axis(point.1, origin.1, size.1)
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
        settings_window: None,
        close_state: CloseState::default(),
        settings_placement: config.settings_placement,
        on_settings_placement: config.on_settings_placement,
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

/// Activates a window and gives its page the keyboard.
///
/// `Window::focus_window` fakes an Alt key press, which leaves the window in
/// its menu mode: the next Space opens the system menu instead of reaching the
/// page. It is only the fallback for when Windows refuses the plain request.
fn bring_to_front(entry: &WebViewEntry) {
    use windows_sys::Win32::UI::WindowsAndMessaging::SetForegroundWindow;
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};

    entry.window.set_minimized(false);
    let activated = match entry.window.window_handle().map(|handle| handle.as_raw()) {
        // SAFETY: The handle belongs to `entry.window`, which outlives the call.
        Ok(RawWindowHandle::Win32(handle)) => unsafe {
            SetForegroundWindow(handle.hwnd.get() as _) != 0
        },
        _ => false,
    };
    if !activated {
        entry.window.focus_window();
    }
    if let Err(error) = entry.webview.focus() {
        tracing::warn!("Could not focus the page: {error}");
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
    fn should_recognize_only_the_settings_page_when_routing_new_windows() {
        assert!(is_settings_url("http://127.0.0.1:3000/settings"));
        assert!(is_settings_url("http://127.0.0.1:3000/settings#spending"));
        assert!(!is_settings_url("http://127.0.0.1:3000/knowledge"));
        assert_eq!(url_section("http://h/settings#spending"), Some("spending"));
        assert_eq!(url_section("http://h/settings#a\";alert(1)"), None);
        assert_eq!(url_section("http://h/settings"), None);
    }

    #[test]
    fn should_close_at_once_when_nothing_is_unsaved() {
        let mut state = CloseState::default();

        assert_eq!(state.request(Closing::Settings), CloseAction::CloseSettings);
        assert_eq!(state.request(Closing::Application), CloseAction::Exit);
    }

    #[test]
    fn should_ask_once_and_close_everything_when_the_main_window_closes_with_drafts() {
        let mut state = CloseState::default();
        state.receive(PageMessage::Dirty(true));

        assert_eq!(state.request(Closing::Application), CloseAction::Ask);
        assert_eq!(state.request(Closing::Application), CloseAction::Refocus);
        assert_eq!(state.receive(PageMessage::Close), CloseAction::Exit);
    }

    #[test]
    fn should_keep_the_windows_when_the_player_cancels() {
        let mut state = CloseState::default();
        state.receive(PageMessage::Dirty(true));
        state.request(Closing::Application);

        assert_eq!(state.receive(PageMessage::Cancel), CloseAction::Nothing);
        assert_eq!(state.request(Closing::Settings), CloseAction::Ask);
        assert_eq!(
            state.receive(PageMessage::Close),
            CloseAction::CloseSettings
        );
    }

    #[test]
    fn should_restore_a_position_only_when_a_monitor_still_covers_it() {
        assert!(is_within((-8, 0), (0, 0), (1920, 1080)));
        assert!(!is_within((2500, 100), (0, 0), (1920, 1080)));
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
