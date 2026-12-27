# DFCompanion work order: native Windows UI with Wry

## Objective and scope

Integrate a native Windows window into DFCompanion using Wry and the Microsoft WebView2 Runtime, while preserving the existing Axum-served HTML/HTMX UI. The deliverable is **one DFC executable and one DFC process** with both the backend and window. A WebView2 runtime may launch its own supporting processes; that does not violate this requirement.

**Lifecycle decision:** closing the UI shuts down DFC itself. Do not implement hide-on-close, a tray application, or a persistent background service. The user can restart DFC later and review persisted/cached activity. Minimize is not close.

**Scope exclusions:** Do not yet change the DFHack Lua plugin's start/stop commands, implement release signing, redesign the web UI, or restructure unrelated application code.

## Existing project assumptions to verify

- The root `dfcompanion` package already has `src/lib.rs` and `src/main.rs`; the latter uses the former.
- The backend is Rust/Tokio/Axum; the interface uses HTML/HTMX.
- DFC is currently launched through the VS Code debugger; the DFHack plugin does not yet own the process lifecycle.
- Windows is the current target. Linux/macOS are not current deliverables.

Inspect the repository and correct any stale assumptions before implementation.

## Architecture

### Cargo layout and dependency boundaries

1. Keep the existing root package, `src/lib.rs`, `src/main.rs`, and source layout in place.
2. Make the root manifest a Cargo workspace manifest **that also remains a package**. Add `crates/dfcompanion-window/` as a library workspace member.
3. Keep Wry, windowing/event-loop, and Windows native-dialog implementation dependencies in the new crate. Keep DFHack, AI, credentials, and HTTP handlers out of it.
4. Keep application orchestration in `main.rs` or an existing suitable orchestration module. The window crate should accept a local URL and expose only the minimal lifecycle/error interface required.
5. Do not introduce a separate GUI executable, a second server, or a generic desktop framework.
6. Pin compatible crate versions through normal Cargo dependency/lockfile practices and consult their current documentation before selecting APIs.

### Event loops and startup

- Investigate the main-thread requirements of the chosen Wry and event-loop versions. Keep native event-loop work on its required thread; run Tokio/Axum without blocking it.
- Use a supported event-loop proxy/channel mechanism to relay backend termination or explicit shutdown requests. Do not move non-Send GUI objects across threads or use polling/sleeps for synchronization.
- Establish the real listening URL from the server configuration; do not assume a fixed port. Wait for an explicit readiness signal or equivalent reliable condition before navigating.
- If startup order must differ due to main-thread constraints, document the reason.
- Reuse existing task cancellation, shutdown, logging, and persistence mechanisms.

### Lifetime and shutdown

- Normal launch starts the backend and opens the window.
- Minimizing/restoring leaves DFC running.
- Window close initiates **graceful shutdown of the entire process**. Do not merely hide the window.
- An explicit stop request (for future plugin integration) uses the same shutdown path. The plugin interface itself is out of scope.
- Unexpected fatal backend termination should request GUI termination and process cleanup, reporting the failure where possible.
- Shutdown should stop new work, gracefully stop Axum, cancel/join background tasks as appropriate, release WebView/window resources, and exit the event loop. Use bounded waits where needed so an unresponsive external API or DFHack connection cannot hang termination indefinitely.
- Prevent duplicate shutdown races and verify the process actually exits.

## WebView2 runtime dependency (release requirement)

Use the **system-installed Evergreen Microsoft Edge WebView2 Runtime**, shared and updated by Windows/Microsoft. Do not bundle the fixed-version runtime or require a separate DFC installer. Microsoft documents the distribution and detection options here:

- [Distribute your app and the WebView2 Runtime](https://learn.microsoft.com/en-us/microsoft-edge/webview2/concepts/distribution)
- [Evergreen versus Fixed Version](https://learn.microsoft.com/en-us/microsoft-edge/webview2/concepts/evergreen-vs-fixed-version)
- [Official WebView2 download](https://developer.microsoft.com/en-us/microsoft-edge/webview2/)

### Detection and failure handling

1. Investigate the selected Wry version's initialization errors and Microsoft's documented runtime detection APIs. Prefer an explicit prerequisite check before starting backend tasks, where practical.
2. **Do not equate installed Microsoft Edge with an installed WebView2 Runtime.**
3. If the runtime is missing, show a **native Windows error dialog independent of WebView2**, explaining the dependency and directing the user to the official WebView2 download page for the Evergreen Runtime.
4. Do not automatically download/install it, request elevation, modify system configuration, or delegate installation to the DFHack plugin. The user installs it separately.
5. After dismissing the dialog, terminate cleanly with a nonzero exit code. Do not leave the Axum server or background workers running.
6. For other WebView initialization failures, show an appropriate native error and log the underlying diagnostic. **Do not mislabel every initialization error as a missing runtime.**
7. Ensure errors remain visible even when launched without a console. If the dialog cannot be displayed, log/report the failure through the available fallback and still exit.

Suggested dialog:

**DFCompanion requires WebView2**

DFCompanion needs Microsoft Edge WebView2 Runtime to display its interface. Install the free Microsoft Edge WebView2 **Evergreen Runtime** from Microsoft's official WebView2 download page, then restart DFCompanion.

If a clickable link is impractical in the native dialog, display a readable URL and include it in the README. Do not attempt to display this error in the WebView itself.

**Testing opportunity:** The developer believes WebView2 is absent on the current test system. If confirmed, test this genuine missing-runtime path **before installing it**. Also design a reproducible test/mocking seam so future testing does not require uninstalling Windows components.

## Security and UI compatibility

- Load only the intended loopback DFC origin in the embedded WebView. Decide explicitly how to handle external links/navigation; do not silently navigate the privileged UI to arbitrary origins.
- Keep credentials and privileged operations in the existing Rust backend. Do not add an unrestricted JavaScript-to-native bridge.
- Review existing loopback HTTP protections. An embedded window does not make an HTTP listener inaccessible to other local clients or browser contexts.
- Verify HTMX updates, streaming chat, settings dialogs, model/provider selection, keyboard shortcuts, clipboard, scrolling, resizing, and error notifications.
- Keep a browser-based **development mode** that does not initialize Wry, including on systems without WebView2. Prefer a small CLI switch or Cargo feature compatible with the existing debugging workflow; choose after inspecting current startup options.

## Work stages and review gates

### Stage 1: Inspect and propose (STOP for review)

Inspect the root manifest, `src/main.rs`, `src/lib.rs`, server startup, readiness, cancellation/shutdown handling, existing CLI/dev behavior, build packaging, and logging. Verify current Wry/event-loop APIs and WebView2 runtime detection/error behavior.

Report a concise design proposal with:

- Workspace/dependency changes and proposed public API of the window crate.
- Main-thread/Tokio scheduling plan and event-loop command mechanism.
- Reliable server readiness and URL discovery.
- Close-to-exit and failure-to-exit coordination.
- WebView2 missing-runtime detection, native dialog, and error classification.
- Browser-only development-mode plan.
- Risks, test strategy, and any required changes to existing behavior.

**Do not implement Stages 2–4 until this proposal has been reviewed and approved.**

### Stage 2: Minimal prototype

After approval, add the workspace crate, start the existing backend and native WebView within the same DFC process, navigate to the ready server, and demonstrate a responsive UI and Tokio runtime. Implement clean basic termination. Keep changes reviewable and narrow.

### Stage 3: Lifecycle and dependency errors

Implement window-close-to-process-shutdown, explicit shutdown signal reuse, fatal backend failure handling, bounded cleanup, missing WebView2 native dialog, differentiated initialization errors, and browser-only development mode. No plugin edits.

### Stage 4: Validation and polish

Run existing formatting/lint/test suites and manually exercise Windows UI and failure scenarios. Document tests not executable in the coding environment. Update focused developer/user documentation for WebView2 prerequisite and browser-only mode.

## Acceptance checklist

- [x] Existing root library and binary layout remains in place; new window code is a separate workspace library.
- [x] One DFC executable/process hosts Axum/Tokio and Wry; no separate DFC GUI process.
- [x] Normal launch shows the existing UI in a native window after backend readiness.
- [x] Window minimize/restore works without shutdown.
- [x] Window close gracefully terminates DFC, including server and background tasks.
- [ ] Explicit shutdown and fatal backend failure converge on controlled termination.
- [x] Shutdown does not hang indefinitely on stalled external operations. (10s bounded timeout)
- [ ] Missing WebView2 produces an actionable native dialog and nonzero exit; no orphan backend.
- [x] Other WebView initialization errors are logged/reported accurately, not mistaken for missing runtime.
- [x] DFC does not install or bundle WebView2. (WebView2Loader.dll is the SDK loader shim, not the runtime)
- [x] Browser-only development mode works without WebView2. (--no-window flag)
- [x] Existing HTMX, chat, settings, clipboard, keyboard, and resizing behavior works.
- [x] Loopback origin/navigation and native-bridge security are reviewed. (navigation_handler blocks non-loopback URLs)
- [x] Existing tests pass; Windows manual test outcomes and limitations are documented.
- [x] No DFHack plugin or unrelated refactoring changes are included.

## Agent reporting

For each approved stage, report changed files, architectural decisions, commands/tests run and results, known limitations, and recommended next step. Favor small commits or reviewable diffs. Do not claim a Windows runtime behavior was verified unless it was actually exercised.
