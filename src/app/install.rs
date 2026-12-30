//! Installation and update of DFCompanion's embedded DFHack scripts.
//!
//! DFCompanion carries its Lua scripts inside its own executable, so the player
//! never has to install a mod by hand. This module owns that:
//!
//! * It asks the connected game where Dwarf Fortress is installed, using
//!   DFHack core RPC, instead of guessing from a Steam library or the location
//!   of the DFCompanion executable.
//! * It compares three hashes of every managed file - embedded, on disk, and
//!   recorded by the last successful installation - and classifies the
//!   installation as current, missing, outdated, modified or of unknown
//!   provenance.
//! * Whenever a connected game is found, or the player asks for a check, it
//!   examines the installation. Anything other than a current, compatible
//!   installation is reported in the dialog and through the notice history,
//!   and AI processing is paused until the player resolves it or resumes
//!   manually.
//! * After writing files it asks for a Dwarf Fortress restart. Scripts are
//!   loaded at game start; DFCompanion does not reload them in a running game.
//!   Once the restarted game answers with a compatible bridge, the next check
//!   finds everything current and resumes AI processing if the check itself
//!   paused it.

use std::sync::Mutex;

use tokio::sync::broadcast;

use crate::lua_bridge::{self, BridgeAnswer, BridgeCompatibility};
use crate::lua_dist;
use crate::lua_install::discovery::{self, GameEnvironment};
use crate::lua_install::{
    apply, inspect, ApplyOptions, FileClassification, InstallCounts, InstallInventory,
    InstallOutcome, InstallState,
};
use crate::notifications::{DisplayMessage, DisplayMessageKind};

/// The environment the coordinator needs from the running application.
///
/// Implemented for the real application by [`AppInstallHost`] and by a fake in
/// tests, so the decision and pause logic can be exercised without a running
/// Dwarf Fortress or DFHack.
pub(crate) trait InstallHost {
    /// Runs a core DFHack console Lua snippet, independent of the DFCompanion
    /// Lua module.
    fn run_snippet(&self, what: &str, code: &str) -> Result<String, String>;
    fn is_paused(&self) -> bool;
    fn pause(&self);
    /// Loads the spending file if needed and tries to resume AI processing.
    /// Returns whether processing is running afterwards; the spending
    /// safeguard may keep it paused.
    fn resume_processing(&self) -> bool;
    fn notify(&self, kind: DisplayMessageKind, text: &str);
}

/// The application as seen by the installation coordinator.
pub(crate) struct AppInstallHost(pub(crate) std::sync::Arc<super::CompanionApp>);

impl InstallHost for AppInstallHost {
    fn run_snippet(&self, what: &str, code: &str) -> Result<String, String> {
        self.0.game_state.run_lua_snippet(what, code)
    }

    fn is_paused(&self) -> bool {
        self.0.is_paused()
    }

    fn pause(&self) {
        self.0.set_paused(true);
    }

    fn resume_processing(&self) -> bool {
        self.0.resume_processing_blocking()
    }

    fn notify(&self, kind: DisplayMessageKind, text: &str) {
        self.0.notifier.notify(DisplayMessage::new(kind, text));
    }
}

/// One managed file, reduced to what the interface needs to show.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct InstallFileLine {
    pub(crate) path: String,
    /// The classification, already turned into a short phrase.
    pub(crate) label: &'static str,
    /// Whether replacing this file needs the second confirmation.
    pub(crate) needs_confirmation: bool,
}

/// Everything the interface shows about script installation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct InstallStatus {
    pub(crate) state: InstallState,
    pub(crate) bridge: BridgeCompatibility,
    /// Whether DFHack itself answered the last examination. The lifecycle
    /// state cannot stand in for this: the DFCompanion scripts are how the
    /// lifecycle is read, so a missing or unusable installation makes the game
    /// look unreachable when it is really running without a companion.
    pub(crate) reachable: bool,
    /// The version of the embedded distribution this build would install.
    pub(crate) version: String,
    /// The mod directory an installation would write to, once it is known.
    pub(crate) target: Option<String>,
    /// Per-classification file counts, once an installation has been examined.
    pub(crate) counts: Option<InstallCounts>,
    /// Files that are not already up to date. Up-to-date files are omitted
    /// because a list of "nothing to do" entries would bury the ones that need
    /// a decision.
    pub(crate) files: Vec<InstallFileLine>,
    /// Files a previous installation recorded that this build no longer ships.
    pub(crate) obsolete: Vec<String>,
    /// Why the installation could not be examined, when that is the case.
    pub(crate) problem: Option<String>,
    /// Extra detail about the running bridge, when it is not compatible.
    pub(crate) bridge_detail: Option<String>,
    /// Whether the interface should open the installation dialog.
    pub(crate) prompt: bool,
    /// Whether an install or refresh is in progress.
    pub(crate) busy: bool,
    /// Read-only instances never write scripts.
    pub(crate) read_only: bool,
}

impl InstallStatus {
    /// Whether there is anything worth showing the player. A user-requested
    /// check is always shown, because the player asked for it; a state the
    /// dialog would not volunteer is not worth a word.
    ///
    /// Read-only instances are deliberately *not* excluded here. Such an
    /// instance cannot write scripts, so it never prompts, but "this game is
    /// not running the scripts this build expects" is as true for it as for any
    /// other instance. Only the dialog is withheld, and `prompt` is what keeps
    /// it withheld.
    pub(crate) fn is_visible(&self) -> bool {
        self.prompt
            || !matches!(
                self.state,
                InstallState::Unavailable | InstallState::Unknown
            )
    }

    /// Whether the dialog must offer to replace files the user may have edited.
    pub(crate) fn requires_confirmation(&self) -> bool {
        self.files.iter().any(|file| file.needs_confirmation)
    }
}

/// Published whenever the installation snapshot changes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum InstallDialogEvent {
    Status(Box<InstallStatus>),
}

/// A request to change or re-examine the script installation.
///
/// Requests from the interface arrive through the worker; reachability reports
/// come from the lifecycle poller. The coordinator processes one at a time so
/// that an installation can never overlap a check.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum InstallRequest {
    /// The lifecycle poller observed whether DFHack core answered. A transition
    /// from not detected to detected starts one examination of the connected
    /// game; repeated reports on the same connection do nothing.
    Reachability { reachable: bool },
    /// The user approved writing the embedded scripts. `overwrite_confirmed`
    /// records the second confirmation required before files DFCompanion cannot
    /// account for are replaced.
    Accept { overwrite_confirmed: bool },
    /// The user asked for a check, from the settings menu or a check action.
    UserCheck,
    /// The user closed the dialog. The state is still reported, but the dialog
    /// is not brought forward again until the next detection or request.
    Dismiss,
}

/// Why an examination could not produce a snapshot.
enum CheckError {
    /// DFHack could not be reached.
    Unreachable(String),
    /// DFHack answered, but something needed for a decision is missing or
    /// unusable.
    Indeterminate(String),
}

impl CheckError {
    fn message(&self) -> &str {
        match self {
            Self::Unreachable(message) | Self::Indeterminate(message) => message.as_str(),
        }
    }

    fn is_unreachable(&self) -> bool {
        matches!(self, Self::Unreachable(_))
    }
}

/// The successful result of examining the connected game.
struct Check {
    environment: GameEnvironment,
    inventory: InstallInventory,
    bridge: BridgeCompatibility,
    bridge_detail: Option<String>,
}

/// A change to AI processing requested by a check.
enum PauseAction {
    Pause,
    Resume,
}

/// Mutable state behind the coordinator's lock.
struct Inner {
    state: InstallState,
    bridge: BridgeCompatibility,
    bridge_detail: Option<String>,
    environment: Option<GameEnvironment>,
    inventory: Option<InstallInventory>,
    problem: Option<String>,
    /// Whether DFHack has answered during the current connection. A new
    /// detection runs a full examination once.
    detected: bool,
    /// Whether DFHack answered the last examination.
    reachable: bool,
    /// Bumped for each detection, so a dismissed dialog does not reappear for
    /// the same connection.
    generation: u64,
    dismissed_generation: Option<u64>,
    /// Set while a user-requested check is being answered, so that its dialog
    /// opens even when the state is current or was dismissed earlier.
    user_requested: bool,
    /// True when this coordinator paused AI processing and may resume it once
    /// the installation becomes current. A pause the user set is never lifted.
    paused_by_check: bool,
    /// True after files were written until the next connection. Re-examining
    /// on the same connection cannot see the old code loaded in the running
    /// game, because the files on disk already match the embedded set; the
    /// pending restart must therefore survive checks until DF reconnects.
    restart_pending: bool,
    /// The last snapshot handed to the interface, so repeated examinations of
    /// an unchanged installation stay silent.
    published: Option<InstallStatus>,
}

impl Default for Inner {
    fn default() -> Self {
        Self {
            state: InstallState::Unavailable,
            bridge: BridgeCompatibility::Unknown,
            bridge_detail: None,
            environment: None,
            inventory: None,
            problem: None,
            detected: false,
            reachable: false,
            generation: 0,
            dismissed_generation: None,
            user_requested: false,
            paused_by_check: false,
            restart_pending: false,
            published: None,
        }
    }
}

/// Owns the installation state machine for one application instance.
pub(crate) struct InstallCoordinator {
    inner: Mutex<Inner>,
    events: broadcast::Sender<InstallDialogEvent>,
    read_only: bool,
    /// Serializes checks and installations. Defined checks take this lock; a
    /// reachability report that finds it held is skipped, because the next poll
    /// will report again.
    operation: Mutex<()>,
}

impl InstallCoordinator {
    pub(crate) fn new(read_only: bool) -> Self {
        Self {
            inner: Mutex::new(Inner::default()),
            events: broadcast::channel(16).0,
            read_only,
            operation: Mutex::new(()),
        }
    }

    /// Subscribes to installation state changes for streaming to the browser.
    pub(crate) fn subscribe(&self) -> broadcast::Receiver<InstallDialogEvent> {
        self.events.subscribe()
    }

    /// The current snapshot, for rendering the page when it is first requested.
    pub(crate) fn status(&self) -> InstallStatus {
        let inner = self.inner.lock().unwrap();
        self.snapshot(&inner)
    }

    /// Runs one request, serializing it against other checks and installations.
    pub(crate) fn handle(&self, request: InstallRequest, host: &dyn InstallHost) {
        if let InstallRequest::Reachability { reachable } = request {
            let Ok(_guard) = self.operation.try_lock() else {
                return;
            };
            self.observe_reachability(host, reachable);
            return;
        }
        let _guard = self
            .operation
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        match request {
            InstallRequest::Accept {
                overwrite_confirmed,
            } => match self.install(host, overwrite_confirmed) {
                Ok(message) => host.notify(DisplayMessageKind::Status, &message),
                Err(message) => host.notify(DisplayMessageKind::Warning, &message),
            },
            InstallRequest::UserCheck => self.user_check(host),
            InstallRequest::Dismiss => self.dismiss(host),
            InstallRequest::Reachability { .. } => unreachable!("handled above"),
        }
    }

    /// Records whether DFHack core is answering.
    ///
    /// A transition to reachable starts one examination; staying reachable does
    /// nothing, so a broken or missing installation is not re-probed on every
    /// poll. Losing reachability returns to the disconnected state, so the next
    /// connection is examined afresh.
    fn observe_reachability(&self, host: &dyn InstallHost, reachable: bool) {
        if !reachable {
            {
                let mut inner = self.inner.lock().unwrap();
                if !inner.detected && inner.state == InstallState::Unavailable {
                    return;
                }
                inner.detected = false;
                inner.restart_pending = false;
                inner.reachable = false;
                inner.state = InstallState::Unavailable;
                inner.bridge = BridgeCompatibility::Unknown;
                inner.bridge_detail = None;
                inner.environment = None;
                inner.inventory = None;
                inner.problem = None;
                inner.user_requested = false;
            }
            self.publish(host);
            return;
        }
        {
            let mut inner = self.inner.lock().unwrap();
            if inner.detected {
                return;
            }
            inner.detected = true;
            inner.restart_pending = false;
            inner.reachable = false;
            inner.generation += 1;
            inner.dismissed_generation = None;
            inner.user_requested = false;
            inner.state = InstallState::Unknown;
            inner.bridge = BridgeCompatibility::Unknown;
            inner.bridge_detail = None;
            inner.environment = None;
            inner.inventory = None;
            inner.problem = None;
        }
        self.publish(host);
        self.run_check(host);
    }

    fn user_check(&self, host: &dyn InstallHost) {
        {
            let mut inner = self.inner.lock().unwrap();
            inner.user_requested = true;
            inner.dismissed_generation = None;
        }
        self.run_check(host);
        {
            let mut inner = self.inner.lock().unwrap();
            inner.user_requested = false;
        }
    }

    fn dismiss(&self, host: &dyn InstallHost) {
        {
            let mut inner = self.inner.lock().unwrap();
            inner.dismissed_generation = Some(inner.generation);
        }
        self.publish(host);
    }

    fn run_check(&self, host: &dyn InstallHost) {
        match self.examine(host) {
            Ok(check) => self.apply_check(host, check),
            Err(error) => self.record_check_failure(host, &error),
        }
    }

    /// Records the result of a successful examination.
    fn apply_check(&self, host: &dyn InstallHost, check: Check) {
        let mut state = combine_state(&check.inventory, &check.bridge);
        {
            let mut inner = self.inner.lock().unwrap();
            if inner.restart_pending && state == InstallState::Current {
                state = restart_required_state();
            }
            inner.state = state;
            inner.bridge = check.bridge;
            inner.bridge_detail = check.bridge_detail;
            inner.problem = None;
            inner.environment = Some(check.environment);
            inner.inventory = Some(check.inventory);
            inner.reachable = true;
        }
        self.publish(host);
    }

    /// Writes the embedded distribution into the connected installation.
    ///
    /// Files are only written after a fresh examination, so the decision is
    /// based on what is on disk right now. After writing, the installation is
    /// inspected again and the running bridge is probed: if the game already
    /// loaded this script set, the installation is current immediately;
    /// otherwise a Dwarf Fortress restart is requested. A successful write
    /// always returns a status message, not a warning.
    fn install(&self, host: &dyn InstallHost, overwrite_confirmed: bool) -> Result<String, String> {
        if self.read_only {
            return Err("Read-only mode: DFCompanion does not change DFHack scripts.".to_owned());
        }
        let check = match self.examine(host) {
            Ok(check) => check,
            Err(error) => {
                let message = error.message().to_owned();
                self.record_check_failure(host, &error);
                return Err(message);
            }
        };
        let Some(mod_dir) = check.environment.mod_dir() else {
            let message = check
                .environment
                .install_dir_problem
                .clone()
                .unwrap_or_else(|| {
                    "DFHack did not report where Dwarf Fortress is installed.".to_owned()
                });
            self.fail(host, &message);
            return Err(message);
        };

        let environment = check.environment.clone();
        let plan = check.inventory.clone();
        // Replacing a locally modified file may overwrite code the running game
        // loaded at startup; the bridge's recorded set hash cannot see that
        // edit, so a restart is required even if the probe looks compatible.
        let replacing_changed_code = plan.files.iter().any(|file| {
            matches!(
                file.classification,
                FileClassification::Modified | FileClassification::UnknownProvenance
            )
        });
        {
            let mut inner = self.inner.lock().unwrap();
            inner.environment = Some(check.environment);
            inner.inventory = Some(check.inventory);
            inner.bridge = check.bridge;
            inner.bridge_detail = check.bridge_detail;
            inner.state = InstallState::Installing;
            inner.problem = None;
        }
        self.publish(host);

        let options = ApplyOptions {
            overwrite_confirmed,
        };
        let outcome = match apply(&mod_dir, options) {
            Ok(outcome) => outcome,
            Err(message) => {
                // Refresh the inventory so the dialog reflects what is actually
                // on disk after a failed write instead of the stale pre-write
                // list.
                let refreshed = inspect(&mod_dir).ok();
                {
                    let mut inner = self.inner.lock().unwrap();
                    if refreshed.is_some() {
                        inner.inventory = refreshed;
                    }
                    inner.state = InstallState::Failed {
                        message: message.clone(),
                    };
                    inner.problem = Some(message.clone());
                    inner.reachable = true;
                }
                self.publish(host);
                return Err(message);
            }
        };
        let summary = describe_write(&outcome, &plan);
        let inventory = match inspect(&mod_dir) {
            Ok(inventory) => inventory,
            Err(message) => {
                let message =
                    format!("The scripts were written, but they could not be verified: {message}");
                {
                    let mut inner = self.inner.lock().unwrap();
                    inner.inventory = None;
                    inner.state = InstallState::Failed {
                        message: message.clone(),
                    };
                    inner.problem = Some(message.clone());
                    inner.reachable = true;
                }
                self.publish(host);
                return Err(format!("{summary} {message}"));
            }
        };
        let (bridge, bridge_detail) = match self.probe_bridge(host) {
            Ok(answer) => self.evaluate_bridge(&answer, &environment),
            Err(message) => (
                BridgeCompatibility::Unknown,
                Some(format!(
                    "the running bridge could not be checked: {message}"
                )),
            ),
        };
        let mut state = combine_state(&inventory, &bridge);
        if replacing_changed_code && outcome.written > 0 && state == InstallState::Current {
            state = restart_required_state();
        }
        {
            let mut inner = self.inner.lock().unwrap();
            inner.environment = Some(environment);
            inner.inventory = Some(inventory);
            inner.bridge = bridge;
            inner.bridge_detail = bridge_detail;
            inner.problem = None;
            inner.restart_pending = outcome.written > 0 && state != InstallState::Current;
            inner.state = state.clone();
        }
        self.publish(host);
        let message = match &state {
            InstallState::Current => {
                format!("{summary} The running game is already using the installed scripts.")
            }
            InstallState::RestartRequired { .. } => {
                format!("{summary} Restart Dwarf Fortress to use the installed scripts.")
            }
            other => format!("{summary} {}", other.explanation()),
        };
        Ok(message)
    }

    /// Compares a probe answer against the embedded distribution, resolving the
    /// loaded file through the reported script search order so that a stale copy
    /// on disk is detected.
    fn evaluate_bridge(
        &self,
        answer: &BridgeAnswer,
        environment: &GameEnvironment,
    ) -> (BridgeCompatibility, Option<String>) {
        let detail = match answer {
            BridgeAnswer::Absent => {
                Some("the running game has not loaded DFCompanion's scripts".to_owned())
            }
            BridgeAnswer::Failed(reason) => Some(reason.clone()),
            BridgeAnswer::Answered(_) => None,
        };
        let facade = lua_bridge::resolve_running_facade(&environment.script_paths);
        let matches = lua_bridge::source_matches_bundled(facade.as_deref());
        (lua_bridge::evaluate(answer, matches), detail)
    }

    /// Asks the connected game to describe its running bridge.
    fn probe_bridge(&self, host: &dyn InstallHost) -> Result<BridgeAnswer, String> {
        let output = host.run_snippet("the DFCompanion bridge", lua_bridge::PROBE_LUA)?;
        lua_bridge::parse_probe_output(&output)
    }

    /// Gathers everything a decision needs.
    fn examine(&self, host: &dyn InstallHost) -> Result<Check, CheckError> {
        let output = host
            .run_snippet("the DFHack environment", discovery::DISCOVERY_LUA)
            .map_err(CheckError::Unreachable)?;
        let report = discovery::parse_report(&output).map_err(CheckError::Indeterminate)?;
        let environment = discovery::interpret(report);
        let mod_dir = environment.mod_dir().ok_or_else(|| {
            CheckError::Indeterminate(environment.install_dir_problem.clone().unwrap_or_else(
                || "DFHack did not report where Dwarf Fortress is installed.".to_owned(),
            ))
        })?;

        let inventory = inspect(&mod_dir).map_err(|message| {
            CheckError::Indeterminate(format!(
                "The DFHack scripts in {} could not be examined: {message}",
                mod_dir.display()
            ))
        })?;

        let (bridge, bridge_detail) = match self.probe_bridge(host) {
            Ok(answer) => self.evaluate_bridge(&answer, &environment),
            // The discovery probe just succeeded, so DFHack is still there. A
            // failed bridge probe therefore says nothing about the bridge, and
            // saying nothing is better than guessing.
            Err(message) => (
                BridgeCompatibility::Unknown,
                Some(format!(
                    "the running bridge could not be checked: {message}"
                )),
            ),
        };

        Ok(Check {
            environment,
            inventory,
            bridge,
            bridge_detail,
        })
    }

    /// Turns a failed examination into published state. Losing DFHack is not a
    /// failure of the installation, so it returns to the disconnected state;
    /// anything else is reported as a failure the user can act on.
    fn record_check_failure(&self, host: &dyn InstallHost, error: &CheckError) {
        {
            let mut inner = self.inner.lock().unwrap();
            if error.is_unreachable() {
                inner.detected = false;
                inner.restart_pending = false;
                inner.reachable = false;
                inner.state = InstallState::Unavailable;
                inner.bridge = BridgeCompatibility::Unknown;
                inner.bridge_detail = None;
                inner.environment = None;
                inner.inventory = None;
                inner.problem = None;
            } else {
                let message = error.message().to_owned();
                inner.state = InstallState::Failed {
                    message: message.clone(),
                };
                inner.problem = Some(message);
                // DFHack answered, so it is there; it is the scripts that are not.
                inner.reachable = true;
            }
        }
        self.publish(host);
    }

    fn fail(&self, host: &dyn InstallHost, message: &str) {
        {
            let mut inner = self.inner.lock().unwrap();
            inner.state = InstallState::Failed {
                message: message.to_owned(),
            };
            inner.problem = Some(message.to_owned());
            inner.reachable = true;
        }
        self.publish(host);
    }

    /// Decides whether this snapshot should pause or resume AI processing.
    /// Returns the action to perform after the inner lock is released.
    fn plan_pause(&self, inner: &mut Inner, host: &dyn InstallHost) -> Option<PauseAction> {
        if inner.state.is_actionable() {
            if !inner.paused_by_check && !host.is_paused() {
                inner.paused_by_check = true;
                return Some(PauseAction::Pause);
            }
        } else if inner.state == InstallState::Current && inner.paused_by_check {
            inner.paused_by_check = false;
            if host.is_paused() {
                return Some(PauseAction::Resume);
            }
        }
        None
    }

    fn snapshot(&self, inner: &Inner) -> InstallStatus {
        let inventory = inner.inventory.as_ref();
        let files = inventory
            .map(|inventory| {
                inventory
                    .files
                    .iter()
                    .filter(|file| file.classification.needs_attention())
                    .map(|file| InstallFileLine {
                        path: file.relative_path.clone(),
                        label: file.classification.label(),
                        needs_confirmation: !file
                            .classification
                            .is_replaceable_without_confirmation(),
                    })
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        let busy = matches!(inner.state, InstallState::Installing);
        let prompt = !self.read_only
            && !busy
            && (inner.user_requested
                || (inner.state.is_actionable()
                    && inner.dismissed_generation != Some(inner.generation)));
        InstallStatus {
            state: inner.state.clone(),
            bridge: inner.bridge.clone(),
            reachable: inner.reachable,
            version: lua_dist::DFC_VERSION.to_owned(),
            target: inner
                .environment
                .as_ref()
                .and_then(|environment| environment.mod_dir())
                .map(|dir| dir.display().to_string()),
            counts: inventory.map(InstallInventory::counts),
            files,
            obsolete: inventory
                .map(|inventory| inventory.obsolete.clone())
                .unwrap_or_default(),
            problem: inner.problem.clone(),
            bridge_detail: inner.bridge_detail.clone(),
            prompt,
            busy,
            read_only: self.read_only,
        }
    }

    /// Publishes the current snapshot and adjusts AI processing for it.
    ///
    /// Repeated examinations are routine, so identical snapshots do not reach
    /// the interface. Re-sending one makes the browser replace the dialog's
    /// contents, which discards a ticked overwrite confirmation and any scroll
    /// position the player was reading.
    fn publish(&self, host: &dyn InstallHost) {
        let (status, changed, action) = {
            let mut inner = self.inner.lock().unwrap();
            let action = self.plan_pause(&mut inner, host);
            let status = self.snapshot(&inner);
            let changed = inner.published.as_ref() != Some(&status);
            if changed {
                inner.published = Some(status.clone());
            }
            (status, changed, action)
        };

        match action {
            Some(PauseAction::Pause) => {
                host.pause();
                host.notify(
                    DisplayMessageKind::Warning,
                    &format!(
                        "AI processing paused: {}. Resolve the script installation, or resume \
                         manually to continue anyway.",
                        status.state.explanation()
                    ),
                );
            }
            Some(PauseAction::Resume) => {
                // Resuming runs the spending safeguard, so the file has to be
                // loaded first and the safeguard may still keep AI paused.
                if host.resume_processing() {
                    host.notify(
                        DisplayMessageKind::Status,
                        "AI processing resumed: the installed DFHack scripts are up to date.",
                    );
                } else {
                    host.notify(
                        DisplayMessageKind::Status,
                        "The installed DFHack scripts are up to date, but AI processing remains \
                         paused by the spending safeguard.",
                    );
                }
            }
            None => {}
        }

        if changed {
            let _ = self
                .events
                .send(InstallDialogEvent::Status(Box::new(status)));
        }
    }
}

/// Chooses the state to show for an examined installation.
///
/// The file inventory decides almost everything. The one case it cannot see is
/// an installation whose files are correct but which the running game is not
/// using: the mod directory may have been written while DFHack was running, or
/// the game may still hold an older copy in memory. That is reported as
/// restart-required, because restarting Dwarf Fortress is what fixes it.
///
/// An unknown bridge is not treated as a failure. It means the probe could not
/// be completed, which is not evidence against the installation.
fn restart_required_state() -> InstallState {
    InstallState::RestartRequired {
        message: "Dwarf Fortress loads the installed scripts when it starts.".to_owned(),
    }
}

fn combine_state(inventory: &InstallInventory, bridge: &BridgeCompatibility) -> InstallState {
    let files = inventory.state();
    if files != InstallState::Current {
        return files;
    }
    match bridge {
        BridgeCompatibility::Compatible | BridgeCompatibility::Unknown => InstallState::Current,
        BridgeCompatibility::Missing => InstallState::RestartRequired {
            message: "DFHack has not loaded DFCompanion's scripts, so the running game has no \
                      companion interface yet."
                .to_owned(),
        },
        BridgeCompatibility::Incompatible { detail } => InstallState::RestartRequired {
            message: format!(
                "The scripts the running game is using are not the ones installed ({detail})."
            ),
        },
    }
}

/// A sentence describing what an installation wrote, including the awkward case
/// where the only thing that changed was the installation record.
fn describe_write(outcome: &InstallOutcome, plan: &InstallInventory) -> String {
    let files = if outcome.written == 0 {
        "No script files needed changing.".to_owned()
    } else {
        format!(
            "Wrote {} script file(s); {} already matched.",
            outcome.written, outcome.unchanged
        )
    };
    let record = if plan.record_missing {
        " Created the installation record."
    } else if plan.metadata_problem.is_some() {
        " Repaired the installation record."
    } else {
        ""
    };
    let obsolete = if outcome.obsolete.is_empty() {
        String::new()
    } else {
        format!(
            " {} file(s) left over from an older version were kept in place and are listed above.",
            outcome.obsolete.len()
        )
    };
    format!("{files}{record}{obsolete}")
}

#[cfg(test)]
mod tests;
