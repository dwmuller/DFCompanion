use std::sync::{
    atomic::{AtomicU64, Ordering},
    Arc, Mutex,
};
use std::time::Duration;
use std::{collections::VecDeque, iter};

use tokio::sync::{mpsc, watch};
use tokio::time::{sleep_until, Instant};
use tracing::debug;

use crate::ai::PersistedChatState;
use crate::chat_session::{ChatEffect, ChatSession, Context};
use crate::game_state::{
    CheckinSettings, GameState, LifecycleSnapshot, LifecycleState, LifecycleStatus,
};
use crate::notifications::{
    DisplayMessage, DisplayMessageKind, InputState, NotificationHistory, NotificationId, Notifier,
};
use crate::{ai, ai_config, ai_tools, chat_commands};

pub(crate) use crate::chat_session::ChatState;

const EVENT_QUEUE_CAPACITY: usize = 50;
const INTERACTIVE_BURST_LIMIT: usize = 8;
/// How often to check the game's state and signals.
const LIFECYCLE_POLL_INTERVAL: Duration = Duration::from_secs(2);
const CHAT_RESTORE_RETRY_INTERVAL: Duration = Duration::from_secs(5);
const KNOWLEDGE_REPORT_ARTICLES: usize = 2;
/// Most recent player-visible messages replayed into the conversation pane
/// when a fortress's saved chat state is restored.
const RESTORED_MESSAGE_LIMIT: usize = 50;

const ORIENT_MESSAGE: &str = "
[Automatic session start] You are now connected to the player's Dwarf
Fortress game. Use the read-only game-state tools to get your bearings on the
fortress, then give the player a brief greeting and summary of its situation.
";

#[derive(Clone, Debug, PartialEq)]
enum ExternalEvent {
    /// Player text bound to the session known when it was submitted.
    UserInput {
        text: String,
        session_id: Option<String>,
    },
    /// Request a hidden orientation turn when a configured fortress is loaded.
    Orient,
    /// An urgent announcement observed in this fortress, identified by ID.
    UrgentAnnouncement { session_id: String, id: i64 },
    /// A loading-state observation, processed ahead of ordinary inputs.
    Lifecycle(LifecycleEvent),
    /// Completion of a restore attempt, fenced by generation and session.
    ChatStateLoaded {
        generation: u64,
        session_id: String,
        result: Result<Option<LoadedChatState>, String>,
    },
    /// Lifecycle observation made during restore, fenced by generation and session.
    ChatRestoreLifecycle {
        generation: u64,
        session_id: String,
        snapshot: LifecycleSnapshot,
    },
    /// A game-time check-in, fenced by session and settings revision.
    PeriodicCheckDue {
        session_id: String,
        revision: u32,
        game_date: String,
    },
    /// A committed snapshot to save; the worker serializes and coalesces saves.
    ChatStateSaveRequested(ChatSaveRequest),
    /// Completion of a save, identified separately from its session generation.
    ChatStateSaved {
        save_id: u64,
        generation: u64,
        session_id: String,
        state: PersistedChatState,
        result: Result<(), String>,
    },
}

#[derive(Clone, Debug, PartialEq)]
enum LifecycleEvent {
    Snapshot(LifecycleSnapshot),
    Unreachable,
}

#[derive(Clone, Debug, PartialEq)]
struct LoadedChatState {
    pub state: String,
    pub current_game_date: String,
    pub newly_initialized: bool,
}

#[derive(Clone, Debug, PartialEq)]
struct ChatSaveRequest {
    pub generation: u64,
    pub session_id: String,
    pub state: PersistedChatState,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ActiveCheckinSettings {
    pub(crate) session_id: String,
    pub(crate) settings: CheckinSettings,
}

#[derive(Clone)]
struct EventQueue {
    interactive_tx: mpsc::Sender<ExternalEvent>,
    queue_tx: mpsc::Sender<ExternalEvent>,
    lifecycle_tx: mpsc::UnboundedSender<ExternalEvent>,
}

impl EventQueue {
    fn new(
        interactive_tx: mpsc::Sender<ExternalEvent>,
        queue_tx: mpsc::Sender<ExternalEvent>,
        lifecycle_tx: mpsc::UnboundedSender<ExternalEvent>,
    ) -> Self {
        Self {
            interactive_tx,
            queue_tx,
            lifecycle_tx,
        }
    }

    fn try_send_interactive(&self, item: ExternalEvent) -> Result<(), String> {
        match self.interactive_tx.try_send(item) {
            Ok(()) => Ok(()),
            Err(mpsc::error::TrySendError::Full(_)) => Err(format!(
                "The interactive event queue is full (capacity {}), failed to send.",
                self.interactive_tx.max_capacity()
            )),
            Err(mpsc::error::TrySendError::Closed(_)) => {
                Err("The interactive event queue is closed, failed to send.".to_owned())
            }
        }
    }

    fn try_send_normal(&self, item: ExternalEvent) -> Result<(), String> {
        match self.queue_tx.try_send(item) {
            Ok(_) => Ok(()),
            Err(mpsc::error::TrySendError::Full(_)) => Err(format!(
                "The event queue is full (capacity {}), failed to send.",
                self.queue_tx.max_capacity()
            )),
            Err(mpsc::error::TrySendError::Closed(_)) => {
                Err("The event queue is closed, failed to send.".to_owned())
            }
        }
    }

    #[cfg(test)]
    fn try_send(&self, item: ExternalEvent) -> Result<(), String> {
        match item {
            ExternalEvent::Lifecycle(event) => self.try_send_lifecycle(event),
            item @ ExternalEvent::UserInput { .. } => self.try_send_interactive(item),
            item @ (ExternalEvent::ChatStateLoaded { .. }
            | ExternalEvent::ChatRestoreLifecycle { .. }
            | ExternalEvent::ChatStateSaveRequested(_)
            | ExternalEvent::ChatStateSaved { .. }) => self.try_send_priority(item),
            item => self.try_send_normal(item),
        }
    }

    fn try_send_priority(&self, item: ExternalEvent) -> Result<(), String> {
        self.lifecycle_tx
            .send(item)
            .map_err(|_| "The priority event queue is closed, failed to send.".to_owned())
    }

    fn try_send_lifecycle(&self, event: LifecycleEvent) -> Result<(), String> {
        self.lifecycle_tx
            .send(ExternalEvent::Lifecycle(event))
            .map_err(|_| "The lifecycle event queue is closed, failed to send.".to_owned())
    }

    #[cfg(test)]
    fn try_send_chat_state_loaded(
        &self,
        generation: u64,
        session_id: String,
        result: Result<Option<LoadedChatState>, String>,
    ) -> Result<(), String> {
        self.try_send_priority(ExternalEvent::ChatStateLoaded {
            generation,
            session_id,
            result,
        })
    }

    #[cfg(test)]
    fn try_send_chat_restore_lifecycle(
        &self,
        generation: u64,
        session_id: String,
        snapshot: LifecycleSnapshot,
    ) -> Result<(), String> {
        self.try_send_priority(ExternalEvent::ChatRestoreLifecycle {
            generation,
            session_id,
            snapshot,
        })
    }
}

struct PendingChatRestore {
    generation: u64,
    session_id: String,
    retry_at: Option<Instant>,
    warned: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct SignalCursor {
    session_id: String,
    last_read: Option<i64>,
    warned_gap: bool,
    paused: Option<bool>,
}

fn prepare_knowledge_baseline(
    saved: Option<String>,
    current_game_date: &str,
    knowledge: &crate::knowledge::KnowledgeBase,
) -> Result<(LoadedChatState, bool), String> {
    let newly_initialized = saved.is_none();
    let (mut state, saved_game_date, original) = match saved {
        Some(json) => {
            let (state, date) = ai::PersistedChatState::from_snapshot_json(&json)?;
            (state, date, Some(json))
        }
        None => (
            ai::PersistedChatState::default(),
            current_game_date.to_owned(),
            None,
        ),
    };
    let needs_save = state.knowledge_versions.is_none();
    let state = if needs_save {
        state.knowledge_versions = Some(knowledge.versions()?);
        state.notes.ensure_fort_history()?;
        state.to_snapshot_json(&saved_game_date)?
    } else {
        original.expect("a new state has no knowledge baseline")
    };
    Ok((
        LoadedChatState {
            state,
            current_game_date: current_game_date.to_owned(),
            newly_initialized,
        },
        needs_save,
    ))
}

/// Main companion application structure, managing the AI, game state, and event
/// queue.
pub struct CompanionApp {
    queue_tx: EventQueue,
    interactive_event_receiver: Mutex<Option<mpsc::Receiver<ExternalEvent>>>,
    normal_event_receiver: Mutex<Option<mpsc::Receiver<ExternalEvent>>>,
    lifecycle_event_receiver: Mutex<Option<mpsc::UnboundedReceiver<ExternalEvent>>>,
    notifier: Notifier,
    pub(crate) history: NotificationHistory,
    pub(crate) ai: ai::AiRuntime,
    pub(crate) settings: crate::settings::SettingsRepository,
    pub(crate) inspection: Arc<crate::inspection::Inspection>,
    read_only: bool,
    /// The state of the AI conversation. All changes go through [`Self::dispatch`].
    session: Mutex<ChatSession>,
    /// Fortress-scoped next note ID. Rollback never restores this counter.
    next_note_id: Mutex<Arc<AtomicU64>>,
    /// Distinguishes restore completions from later fortress activations.
    lifecycle_generation: AtomicU64,
    /// Whether urgent announcements and knowledge updates can start a turn. Off by
    /// default because automatic turns spend tokens without the player asking.
    event_turns: std::sync::atomic::AtomicBool,
    /// Whether the AI gets game-time check-ins. Off by default.
    periodic_turns: std::sync::atomic::AtomicBool,
    checkin_settings: watch::Sender<Option<ActiveCheckinSettings>>,
    last_checkin_received: Mutex<Option<(String, u32, u64)>>,
    signal_cursor: Mutex<Option<SignalCursor>>,
    game_state: GameState,
    chat_state: watch::Sender<ChatState>,
    rollback_floor: watch::Sender<Option<NotificationId>>,
    knowledge_problem: Mutex<Option<String>>,
    knowledge_changed: watch::Sender<()>,
    /// How far the game has loaded, kept current by the lifecycle poller.
    lifecycle: watch::Sender<LifecycleStatus>,
}

impl CompanionApp {
    /// Load a companion application instance from the default configuration and the given research base.
    pub fn load(
        research_base: Option<std::path::PathBuf>,
        read_only: bool,
    ) -> Result<Arc<Self>, String> {
        let mut configurations = ai_config::ConfigurationRepository::load_default()?;
        let mut settings = crate::settings::SettingsRepository::load_default()?;
        if read_only {
            configurations.set_read_only();
            settings.set_read_only();
        }
        // Build a fresh NotificationHistory for the loaded configuration.
        let history = NotificationHistory::new();
        let knowledge = Arc::new(if read_only {
            crate::knowledge::KnowledgeBase::load_read_only(research_base)?
        } else {
            crate::knowledge::KnowledgeBase::load(research_base)?
        });
        Ok(Self::with_config_channels_and_knowledge(
            configurations,
            history,
            knowledge,
            settings,
            read_only,
        ))
    }

    fn with_config_channels_and_knowledge(
        configurations: ai_config::ConfigurationRepository,
        history: NotificationHistory,
        knowledge: Arc<crate::knowledge::KnowledgeBase>,
        settings: crate::settings::SettingsRepository,
        read_only: bool,
    ) -> Arc<Self> {
        let (interactive_tx, interactive_rx) = mpsc::channel(EVENT_QUEUE_CAPACITY);
        let (queue_tx, queue_rx) = mpsc::channel(EVENT_QUEUE_CAPACITY);
        let (lifecycle_tx, lifecycle_rx) = mpsc::unbounded_channel();
        let event_queue = EventQueue::new(interactive_tx, queue_tx, lifecycle_tx);
        // `history` is passed in directly.
        let notifier = Notifier::new(history.clone());
        if read_only {
            notifier.notify(DisplayMessage::new(
                DisplayMessageKind::Warning,
                "Read-only mode: fortress and configuration changes are disabled. Chat and AI note changes are temporary; automatic announcement responses, periodic check-ins and telemetry are disabled.",
            ));
        }
        let lifecycle = watch::channel(LifecycleStatus::default()).0;
        let game_state =
            GameState::new_with_mode(notifier.clone(), lifecycle.subscribe(), read_only);
        let ai = ai::AiRuntime::with_knowledge(configurations, game_state.clone(), knowledge);
        Arc::new(Self {
            queue_tx: event_queue.clone(),
            interactive_event_receiver: Mutex::new(Some(interactive_rx)),
            normal_event_receiver: Mutex::new(Some(queue_rx)),
            lifecycle_event_receiver: Mutex::new(Some(lifecycle_rx)),
            notifier,
            history,
            ai,
            settings,
            inspection: crate::inspection::Inspection::new(),
            read_only,
            session: Mutex::new(ChatSession::new()),
            next_note_id: Mutex::new(Arc::new(AtomicU64::new(1))),
            lifecycle_generation: AtomicU64::new(0),
            event_turns: Default::default(),
            periodic_turns: Default::default(),
            checkin_settings: watch::channel(None).0,
            last_checkin_received: Mutex::new(None),
            signal_cursor: Mutex::new(None),
            game_state,
            chat_state: watch::channel(ChatState::Idle).0,
            rollback_floor: watch::channel(None).0,
            knowledge_problem: Mutex::new(None),
            knowledge_changed: watch::channel(()).0,
            lifecycle,
        })
    }

    pub fn notifier(&self) -> &Notifier {
        &self.notifier
    }

    pub(crate) fn is_read_only(&self) -> bool {
        self.read_only
    }

    pub fn enable_tool_evidence(&self) {
        self.inspection.enable_tool_capture();
    }

    pub async fn run_knowledge_watcher(self: Arc<Self>) {
        if !self.ai.knowledge.live_loading_enabled() {
            return;
        }
        let mut articles = match self.ai.knowledge.articles() {
            Ok(articles) => articles,
            Err(error) => {
                self.notifier
                    .notify(DisplayMessage::new(DisplayMessageKind::Warning, error));
                return;
            }
        };
        let mut previous = std::collections::BTreeSet::new();
        loop {
            let knowledge = self.ai.knowledge.clone();
            let result = tokio::task::spawn_blocking(move || {
                let errors = knowledge.refresh()?;
                Ok::<_, String>((errors, knowledge.articles()?))
            })
            .await;
            let errors: std::collections::BTreeSet<String> = match result {
                Ok(Ok((errors, current))) => {
                    let changes = crate::knowledge::KnowledgeChanges::between(&articles, &current);
                    articles = current;
                    if !changes.is_empty() || (errors.is_empty() && !previous.is_empty()) {
                        self.knowledge_changed.send_modify(|_| {});
                    }
                    errors.into_iter().collect()
                }
                Ok(Err(error)) => [error].into_iter().collect(),
                Err(error) => [format!("Could not refresh knowledge articles: {error}")]
                    .into_iter()
                    .collect(),
            };
            for error in errors.difference(&previous) {
                self.notifier
                    .notify(DisplayMessage::new(DisplayMessageKind::Warning, error));
            }
            previous = errors;
            tokio::time::sleep(Duration::from_secs(2)).await;
        }
    }

    fn deliver_pending_knowledge(self: &Arc<Self>) {
        let (current, articles) = match self.ai.knowledge.versioned_articles() {
            Ok(current) => {
                *self.knowledge_problem.lock().unwrap() = None;
                current
            }
            Err(error) => {
                let mut problem = self.knowledge_problem.lock().unwrap();
                if problem.as_deref() != Some(&error) {
                    tracing::warn!("{error}");
                    self.notifier.notify(DisplayMessage::new(
                        DisplayMessageKind::Warning,
                        format!("Knowledge changes cannot be tracked: {error}"),
                    ));
                    *problem = Some(error);
                }
                return;
            }
        };
        let mut baseline = {
            let session = self.session.lock().unwrap();
            if session.has_pending_knowledge_changes() {
                return;
            }
            let Some(baseline) = session.shared_knowledge_versions() else {
                return;
            };
            baseline
        };
        loop {
            let batch = crate::knowledge::KnowledgeChanges::from_versions(
                &baseline,
                &current,
                &articles,
                KNOWLEDGE_REPORT_ARTICLES,
            );
            if batch.is_empty() {
                break;
            }
            batch.apply_to(Arc::make_mut(&mut baseline));
            let mut text = String::from("Knowledge articles changed: ");
            text.push_str(
                &batch
                    .articles
                    .values()
                    .map(|change| format!("{} ({})", change.id, change.change))
                    .collect::<Vec<_>>()
                    .join(", "),
            );
            let id = self.notifier.notify(
                DisplayMessage::new(DisplayMessageKind::Status, text)
                    .with_input_state(InputState::Pending),
            );
            self.dispatch(|session, context| session.knowledge_update(context, batch, Some(id)));
        }
    }

    pub(crate) fn submit_user_input(&self, text: String) -> Result<(), String> {
        let session_id = self.lifecycle.borrow().session_id.clone();
        self.queue_tx
            .try_send_interactive(ExternalEvent::UserInput { text, session_id })
    }

    pub(crate) fn orient(&self) -> Result<(), String> {
        self.queue_tx.try_send_normal(ExternalEvent::Orient)
    }

    fn observe_lifecycle(&self, snapshot: LifecycleSnapshot) -> Result<(), String> {
        self.queue_tx
            .try_send_lifecycle(LifecycleEvent::Snapshot(snapshot))
    }

    fn observe_lifecycle_unreachable(&self) -> Result<(), String> {
        self.queue_tx
            .try_send_lifecycle(LifecycleEvent::Unreachable)
    }

    fn submit_urgent_announcement(&self, session_id: &str, id: i64) -> Result<(), String> {
        let lifecycle = self.lifecycle.borrow();
        if lifecycle.state != LifecycleState::MapLoaded
            || lifecycle.session_id.as_deref() != Some(session_id)
        {
            return Err("The fortress session changed; retry.".into());
        }
        debug!(announcement_id = id, "Received urgent announcement");
        self.queue_tx
            .try_send_normal(ExternalEvent::UrgentAnnouncement {
                session_id: session_id.to_owned(),
                id,
            })
    }

    fn submit_checkin(
        &self,
        session_id: &str,
        revision: u32,
        tick: u64,
        game_date: String,
    ) -> Result<(), String> {
        let _session = self.session.lock().unwrap();
        let lifecycle = self.lifecycle.borrow();
        let settings = self.checkin_settings.borrow();
        if lifecycle.state != LifecycleState::MapLoaded
            || lifecycle.session_id.as_deref() != Some(session_id)
            || !settings.as_ref().is_some_and(|active| {
                active.session_id == session_id
                    && active.settings.revision == revision
                    && active.settings.interval.is_some()
            })
        {
            return Err("The check-in settings or fortress session changed; retry.".into());
        }
        let mut last = self.last_checkin_received.lock().unwrap();
        if last
            .as_ref()
            .is_some_and(|(session, previous_revision, previous_tick)| {
                session == session_id && *previous_revision == revision && *previous_tick >= tick
            })
        {
            return Ok(());
        }
        self.queue_tx
            .try_send_normal(ExternalEvent::PeriodicCheckDue {
                session_id: session_id.to_owned(),
                revision,
                game_date,
            })?;
        *last = Some((session_id.to_owned(), revision, tick));
        Ok(())
    }

    pub(crate) fn chat_state(&self) -> ChatState {
        *self.chat_state.borrow()
    }

    pub(crate) fn subscribe_chat_state(&self) -> watch::Receiver<ChatState> {
        self.chat_state.subscribe()
    }

    pub fn set_paused(self: &Arc<Self>, paused: bool) {
        self.dispatch(|session, context| session.set_paused(context, paused));
    }

    pub(crate) fn is_paused(&self) -> bool {
        self.chat_state() == ChatState::Paused
    }

    fn report_chat_state_loaded(
        &self,
        generation: u64,
        session_id: String,
        result: Result<Option<LoadedChatState>, String>,
    ) -> Result<(), String> {
        self.queue_tx
            .try_send_priority(ExternalEvent::ChatStateLoaded {
                generation,
                session_id,
                result,
            })
    }

    fn report_chat_restore_lifecycle(
        &self,
        generation: u64,
        session_id: String,
        snapshot: LifecycleSnapshot,
    ) -> Result<(), String> {
        self.queue_tx
            .try_send_priority(ExternalEvent::ChatRestoreLifecycle {
                generation,
                session_id,
                snapshot,
            })
    }

    fn report_chat_state_save_requested(&self, request: ChatSaveRequest) -> Result<(), String> {
        self.queue_tx
            .try_send_priority(ExternalEvent::ChatStateSaveRequested(request))
    }

    fn report_chat_state_saved(
        &self,
        save_id: u64,
        generation: u64,
        session_id: String,
        state: PersistedChatState,
        result: Result<(), String>,
    ) -> Result<(), String> {
        self.queue_tx
            .try_send_priority(ExternalEvent::ChatStateSaved {
                save_id,
                generation,
                session_id,
                state,
                result,
            })
    }

    /// The id of the oldest notification currently eligible for a rollback,
    /// if any. See [`session::Session::rollback_floor`].
    pub(crate) fn rollback_floor(&self) -> Option<NotificationId> {
        *self.rollback_floor.borrow()
    }

    pub(crate) fn subscribe_rollback_floor(&self) -> watch::Receiver<Option<NotificationId>> {
        self.rollback_floor.subscribe()
    }

    /// A snapshot of the game's loading state.
    pub(crate) fn lifecycle(&self) -> LifecycleStatus {
        self.lifecycle.borrow().clone()
    }

    /// Subscribes to changes in the game's loading state.
    pub fn subscribe_lifecycle(&self) -> watch::Receiver<LifecycleStatus> {
        self.lifecycle.subscribe()
    }

    /// Records the game's loading state from a boolean reading, notifying the
    /// player when the state actually changes.
    #[cfg(test)]
    pub(crate) fn update_lifecycle(
        &self,
        world_loaded: bool,
        map_loaded: bool,
        fortress_name: Option<String>,
        session_id: Option<String>,
    ) {
        let state = if map_loaded {
            LifecycleState::MapLoaded
        } else if world_loaded {
            LifecycleState::WorldLoaded
        } else {
            LifecycleState::Initialized
        };
        self.set_lifecycle(state, fortress_name, session_id, None);
    }

    fn update_lifecycle_snapshot(self: &Arc<Self>, snapshot: LifecycleSnapshot) {
        let state = if snapshot.map_loaded {
            LifecycleState::MapLoaded
        } else if snapshot.world_loaded {
            LifecycleState::WorldLoaded
        } else {
            LifecycleState::Initialized
        };
        let session_id = snapshot.session_id.clone();
        let checkin = snapshot.checkin.clone();
        self.set_lifecycle(
            state,
            Some(snapshot.fortress_name),
            snapshot.session_id,
            snapshot.fortress_persona_id,
        );
        if let (Some(session_id), Some(settings)) = (session_id.as_deref(), checkin) {
            self.apply_checkin_settings(session_id, settings);
        } else {
            let mut session = self.session.lock().unwrap();
            let lifecycle = self.lifecycle.borrow();
            if lifecycle.state == LifecycleState::MapLoaded {
                tracing::warn!("Loaded fortress snapshot omitted check-in settings.");
                if session_id.as_deref().is_some_and(|id| {
                    lifecycle.session_id.as_deref() == Some(id)
                        && self
                            .checkin_settings
                            .borrow()
                            .as_ref()
                            .is_some_and(|active| active.session_id == id)
                }) {
                    return;
                }
            }
            drop(lifecycle);
            let changed = self.periodic_turns.swap(false, Ordering::Relaxed);
            let event_changed = self.event_turns.swap(false, Ordering::Relaxed);
            self.checkin_settings.send_replace(None);
            if changed || event_changed {
                for effect in session.automatic_turns_changed(&self.session_context()) {
                    self.perform(effect);
                }
            }
        }
    }

    pub(crate) async fn set_fortress_persona(
        &self,
        persona_id: Option<&str>,
        expected_session: &str,
    ) -> Result<(), String> {
        let lifecycle = self.lifecycle.borrow().clone();
        if lifecycle.state != LifecycleState::MapLoaded {
            return Err("A fortress must be loaded to choose its Persona.".to_owned());
        }
        let session_id = lifecycle
            .session_id
            .as_deref()
            .ok_or_else(|| "The loaded fortress session is unavailable.".to_owned())?;
        if expected_session != session_id {
            return Err("The fortress changed; reopen its Persona selection and try again.".into());
        }
        let session_id = session_id.to_owned();
        let selected_persona_id = persona_id.map(str::to_owned);
        let rpc_persona_id = selected_persona_id.clone();
        let game_session_id = session_id.clone();
        self.game_state
            .run(move |game_state| {
                game_state.save_settings(
                    &game_session_id,
                    Some(rpc_persona_id.as_deref().unwrap_or_default()),
                )
            })
            .await?;
        let mut same_session = false;
        self.lifecycle.send_if_modified(|status| {
            if status.state != LifecycleState::MapLoaded
                || status.session_id.as_deref() != Some(&session_id)
            {
                false
            } else {
                same_session = true;
                if status.fortress_persona_id == selected_persona_id {
                    false
                } else {
                    status.fortress_persona_id = selected_persona_id;
                    true
                }
            }
        });
        if !same_session {
            return Err(
                "The fortress changed while its Persona was being saved. Reload and try again."
                    .to_owned(),
            );
        }
        Ok(())
    }

    /// Records that DFHack could not be reached, keeping the last fortress
    /// name so the UI can still name it.
    fn mark_lifecycle_unreachable(&self) {
        self.set_lifecycle(LifecycleState::Unreachable, None, None, None);
    }

    fn set_lifecycle(
        &self,
        state: LifecycleState,
        fortress_name: Option<String>,
        session_id: Option<String>,
        fortress_persona_id: Option<String>,
    ) {
        // Only touch the watch value when something actually changed, so
        // subscribers are not woken by every poll that sees the same state.
        let name = fortress_name
            .as_ref()
            .filter(|name| !name.is_empty())
            .cloned();
        let mut lifecycle_changed = false;
        self.lifecycle.send_if_modified(|status| {
            let state_changed = status.state != state;
            status.state = state;
            let name_changed = match &name {
                Some(name) if status.fortress_name.as_deref() != Some(name.as_str()) => {
                    status.fortress_name = Some(name.clone());
                    true
                }
                _ => false,
            };
            let session_changed = match &session_id {
                Some(session_id) if status.session_id.as_ref() != Some(session_id) => {
                    status.session_id = Some(session_id.clone());
                    true
                }
                _ => false,
            };
            let persona_changed = if state == LifecycleState::MapLoaded {
                match &fortress_persona_id {
                    Some(persona_id) if status.fortress_persona_id.as_ref() != Some(persona_id) => {
                        status.fortress_persona_id = Some(persona_id.clone());
                        true
                    }
                    None if status.fortress_persona_id.is_some() => {
                        status.fortress_persona_id = None;
                        true
                    }
                    _ => false,
                }
            } else if state != LifecycleState::Unreachable {
                let changed = status.fortress_persona_id.is_some();
                status.fortress_persona_id = None;
                changed
            } else {
                false
            };
            lifecycle_changed = state_changed || name_changed || session_changed || persona_changed;
            lifecycle_changed
        });
        if lifecycle_changed {
            if state == LifecycleState::Unreachable {
                tracing::warn!(
                    fortress_name = ?fortress_name,
                    "Lost contact with DFHack"
                );
            } else {
                tracing::info!(
                    ?state,
                    fortress_name = ?fortress_name,
                    session_id = ?session_id,
                    "Dwarf Fortress lifecycle changed"
                );
            }
            let message = match state {
                LifecycleState::MapLoaded => match self.lifecycle.borrow().fortress_name.as_deref()
                {
                    Some(name) => format!("Fortress loaded: {name}."),
                    None => "A fortress is loaded.".to_owned(),
                },
                LifecycleState::WorldLoaded => "A world is loaded; no fortress yet.".to_owned(),
                LifecycleState::Initialized => "No world is loaded.".to_owned(),
                LifecycleState::Unreachable => "Lost contact with DFHack.".to_owned(),
            };
            self.notifier
                .notify(DisplayMessage::new(DisplayMessageKind::Status, message));
        }
    }

    /// Polls DFHack for lifecycle, announcement, and check-in state until aborted.
    pub async fn run_lifecycle_poller(self: Arc<CompanionApp>) {
        let mut last_snapshot = None;
        let mut unreachable = false;
        loop {
            match self.game_state.run(|game| game.query_lifecycle()).await {
                Ok(snapshot) => {
                    if unreachable || last_snapshot.as_ref() != Some(&snapshot) {
                        if let Err(error) = self.observe_lifecycle(snapshot.clone()) {
                            tracing::warn!(%error, "Could not queue lifecycle observation");
                        } else {
                            last_snapshot = Some(snapshot.clone());
                            unreachable = false;
                        }
                    }
                    if let Some(session_id) = snapshot.session_id.as_deref() {
                        if let Err(error) = self.poll_game_signals(session_id).await {
                            tracing::warn!(%error, "Could not poll game signals");
                        }
                    }
                }
                Err(_) => {
                    if !unreachable {
                        if let Err(error) = self.observe_lifecycle_unreachable() {
                            tracing::warn!(%error, "Could not queue unreachable lifecycle");
                        } else {
                            unreachable = true;
                        }
                    }
                }
            }
            tokio::time::sleep(LIFECYCLE_POLL_INTERVAL).await;
        }
    }

    async fn poll_game_signals(self: &Arc<Self>, session_id: &str) -> Result<(), String> {
        let cursor = self.signal_cursor.lock().unwrap().clone();
        let Some(cursor) = cursor.filter(|cursor| cursor.session_id == session_id) else {
            return Ok(());
        };
        let query_session = session_id.to_owned();
        let last_read = cursor.last_read;
        let signals = self
            .game_state
            .run(move |game| game.poll_signals(&query_session, last_read))
            .await?;
        if self.lifecycle.borrow().state != LifecycleState::MapLoaded
            || self.lifecycle.borrow().session_id.as_deref() != Some(session_id)
        {
            return Ok(());
        }
        if signals.retention_gap && !cursor.warned_gap {
            self.notifier.notify(DisplayMessage::new(
                DisplayMessageKind::Warning,
                "Some game announcements may no longer be retained by Dwarf Fortress.",
            ));
        }
        if cursor.paused != Some(signals.paused) {
            tracing::debug!(paused = signals.paused, "Game pause state observed");
        }
        if let Some(&id) = signals.ids.last() {
            self.submit_urgent_announcement(session_id, id)?;
        }
        {
            let mut active = self.signal_cursor.lock().unwrap();
            if active.as_ref() != Some(&cursor) {
                return Ok(());
            }
            if let Some(active) = active.as_mut() {
                active.last_read = signals.last_scanned_id.or(active.last_read);
                active.warned_gap |= signals.retention_gap;
                active.paused = Some(signals.paused);
            }
        }

        if self.read_only {
            return Ok(());
        }
        let checkin = &signals.checkin;
        if let (Some(interval), Some(due)) = (checkin.interval, checkin.next_due) {
            if checkin.pending_tick.is_some() || signals.game_tick >= due {
                let next_due = if signals.game_tick >= due {
                    let elapsed = ((signals.game_tick - due) / u64::from(interval))
                        .checked_add(1)
                        .ok_or_else(|| "The check-in deadline overflowed.".to_owned())?;
                    elapsed
                        .checked_mul(u64::from(interval))
                        .and_then(|ticks| due.checked_add(ticks))
                        .ok_or_else(|| "The check-in deadline overflowed.".to_owned())?
                } else {
                    due
                };
                let tick = if signals.game_tick >= due {
                    due
                } else {
                    checkin
                        .pending_tick
                        .expect("a pending check-in was checked")
                };
                let date = if signals.game_tick >= due {
                    signals.game_date.clone()
                } else {
                    checkin
                        .pending_date
                        .clone()
                        .expect("pending check-in date was validated")
                };
                self.submit_checkin(session_id, checkin.revision, tick, date)?;
                let query_session = session_id.to_owned();
                let revision = checkin.revision;
                let pending = checkin.pending_tick;
                self.game_state
                    .run(move |game| {
                        game.advance_checkin(&query_session, revision, due, pending, next_due)
                    })
                    .await?;
            }
        }
        Ok(())
    }

    /// What the session needs to know about the world to handle an event.
    fn session_context(&self) -> Context {
        let lifecycle = self.lifecycle.borrow();
        Context {
            configuration: self.ai.configurations.active_for_persona(
                (lifecycle.state == LifecycleState::MapLoaded)
                    .then_some(lifecycle.fortress_persona_id.as_deref())
                    .flatten(),
            ),
            event_turns: self.event_turns_enabled(),
            periodic_turns: self.periodic_turns_enabled(),
            next_note_id: self.next_note_id.lock().unwrap().load(Ordering::Relaxed),
        }
    }

    /// Updates the session and carries out the effects it returns.
    ///
    /// Effects are carried out while the session is locked, so that those of
    /// concurrent events keep their order. They never wait: slow work is
    /// spawned and reports back with another event.
    fn dispatch(
        self: &Arc<Self>,
        update: impl FnOnce(&mut ChatSession, &Context) -> Vec<ChatEffect>,
    ) {
        self.update_session(|session, context| ((), update(session, context)));
    }

    fn update_session<T>(
        self: &Arc<Self>,
        update: impl FnOnce(&mut ChatSession, &Context) -> (T, Vec<ChatEffect>),
    ) -> T {
        let mut session = self.session.lock().unwrap();
        let (result, effects) = update(&mut session, &self.session_context());
        for effect in effects {
            self.perform(effect);
        }
        if !session.has_pending_knowledge_changes() {
            self.knowledge_changed.send_modify(|_| {});
        }
        result
    }

    fn perform(self: &Arc<Self>, effect: ChatEffect) {
        match effect {
            ChatEffect::Notify(message) => {
                let kind = message.kind.key();
                let id = self.notifier.notify(message);
                crate::telemetry::emit(
                    "notification_published",
                    serde_json::json!({"notification_id": id.0, "kind": kind}),
                );
            }
            ChatEffect::TransitionInputs { through, from, to } => {
                self.notifier.transition_inputs(through, from, to);
            }
            ChatEffect::PublishChatState(state) => {
                let previous = self.chat_state.send_replace(state);
                debug!(previous = ?previous, current = ?state, "Published chat state");
            }
            ChatEffect::PublishRollbackFloor(floor) => {
                self.rollback_floor.send_replace(floor);
            }
            ChatEffect::TruncateLog(from) => {
                self.history.truncate_from(from);
            }
            ChatEffect::PersistChatState(state) => {
                if self.read_only {
                    debug!("Chat state is temporary in read-only mode.");
                    return;
                }
                let lifecycle = self.lifecycle.borrow();
                let Some(session_id) = lifecycle
                    .session_id
                    .clone()
                    .filter(|_| lifecycle.state == LifecycleState::MapLoaded)
                else {
                    debug!(
                        "Committed chat state is not being saved because no fortress is loaded."
                    );
                    return;
                };
                let request = ChatSaveRequest {
                    generation: self.lifecycle_generation.load(Ordering::Relaxed),
                    session_id,
                    state,
                };
                if let Err(error) = self.report_chat_state_save_requested(request) {
                    tracing::warn!(error = %error, "Could not queue chat state save");
                }
            }
            ChatEffect::StartTurn {
                turn_id,
                configuration,
                history,
                prompt,
                cancel,
                notes,
                announcement_cursors,
            } => {
                let this = self.clone();
                let allocator = self.next_note_id.lock().unwrap().clone();
                let snapshot = self.history.subscribe_from(None);
                let input_ids: Vec<_> = snapshot
                    .backlog
                    .iter()
                    .filter(|(id, message)| {
                        message.input_state == Some(InputState::Processing)
                            && prompt.through.is_some_and(|through| *id <= through.0)
                    })
                    .map(|(id, _)| *id)
                    .collect();
                let session_id = self.lifecycle().session_id;
                let notification_epoch = snapshot.epoch;
                tokio::spawn(async move {
                    let _ = this.inspection.scope(crate::telemetry::operation("turn", &configuration, async {
                        crate::telemetry::emit(
                            "turn_dispatched",
                            serde_json::json!({"turn_id": turn_id, "turn_source": prompt.kind.telemetry_source(),
                                "input_notification_ids": input_ids, "notification_epoch": notification_epoch, "session_id": session_id}),
                        );
                        let mut result = this
                            .ai
                            .run_turn_with_notes(
                                &configuration,
                                &history,
                                &prompt,
                                &cancel,
                                notes,
                                allocator,
                                announcement_cursors,
                            )
                            .await;
                        if result.as_ref().is_ok_and(|output| {
                            output
                                .notes
                                .as_ref()
                                .is_some_and(|notes| notes.has_changes())
                        }) && !this.game_state.map_loaded()
                        {
                            result = Err(ai::TurnError::Failed(
                            "The fortress was unloaded before the note changes could be committed."
                                .to_owned(),
                        ));
                        }
                        let outcome = result.as_ref().map(|_| ()).map_err(|error| match error {
                            ai::TurnError::Cancelled => ai::TurnError::Cancelled,
                            ai::TurnError::Failed(message) => {
                                ai::TurnError::Failed(message.clone())
                            }
                        });
                        this.dispatch(|session, context| session.turn_finished(context, turn_id, result));
                        outcome
                    }))
                    .await;
                });
            }
            ChatEffect::StartCompaction {
                compaction_id,
                configuration,
                history,
                cancel,
                notes,
            } => {
                let this = self.clone();
                let session_id = self.lifecycle().session_id;
                tokio::spawn(async move {
                    let _ = this
                        .inspection
                        .scope(crate::telemetry::operation(
                            "compaction",
                            &configuration,
                            async {
                                crate::telemetry::emit(
                                    "compaction_dispatched",
                                    serde_json::json!({"compaction_id": compaction_id, "session_id": session_id}),
                                );
                                let result = this
                                    .ai
                                    .compact_history(&configuration, &history, &cancel, &notes)
                                    .await;
                                let outcome =
                                    result.as_ref().map(|_| ()).map_err(|error| match error {
                                        ai::TurnError::Cancelled => ai::TurnError::Cancelled,
                                        ai::TurnError::Failed(message) => {
                                            ai::TurnError::Failed(message.clone())
                                        }
                                    });
                                this.dispatch(|session, context| {
                                    session.compaction_finished(context, compaction_id, result)
                                });
                                outcome
                            },
                        ))
                        .await;
                });
            }
            ChatEffect::Block { reason } => {
                tracing::warn!(%reason, "AI processing blocked; pausing fortress");
                let this = self.clone();
                tokio::spawn(async move {
                    let pause_result = this.pause_for_ai_block(&reason).await;
                    this.notifier.notify(DisplayMessage::new(
                        DisplayMessageKind::Warning,
                        blocked_warning_message(&reason, pause_result),
                    ));
                });
            }
        }
    }

    /// Pauses a running fortress if AI processing becomes blocked.
    async fn pause_for_ai_block(&self, reason: &str) -> Result<bool, String> {
        // If this triggers we might have to move a test to live tests, or find
        // another way to simulate AI blocking.
        debug!(%reason, "Pausing for AI block");
        let reason = reason.to_owned();
        if self.read_only {
            return Err("The fortress cannot be paused in read-only mode.".to_owned());
        }
        if cfg!(test) {
            return Ok(false);
        }
        self.game_state
            .run(move |game| game.pause_for_ai_block(&reason))
            .await
            .map_err(|error| format!("Failed to pause for AI block: {error}"))
    }

    fn has_active_configuration(&self) -> bool {
        matches!(self.ai.configurations.active(), Ok(Some(_)))
    }

    fn event_turns_enabled(&self) -> bool {
        !self.read_only && self.event_turns.load(std::sync::atomic::Ordering::Relaxed)
    }

    fn periodic_turns_enabled(&self) -> bool {
        !self.read_only
            && self
                .periodic_turns
                .load(std::sync::atomic::Ordering::Relaxed)
    }

    fn apply_checkin_settings(
        self: &Arc<Self>,
        session_id: &str,
        mut settings: CheckinSettings,
    ) -> bool {
        let mut session = self.session.lock().unwrap();
        let lifecycle = self.lifecycle.borrow();
        if lifecycle.state != LifecycleState::MapLoaded
            || lifecycle.session_id.as_deref() != Some(session_id)
        {
            return false;
        }
        drop(lifecycle);
        let previous = self.checkin_settings.borrow().clone();
        if let Some(active) = previous
            .as_ref()
            .filter(|active| active.session_id == session_id)
        {
            if active.settings.revision > settings.revision {
                settings.interval = active.settings.interval;
                settings.revision = active.settings.revision;
            }
            if active.settings.event_revision > settings.event_revision {
                settings.event_turns = active.settings.event_turns;
                settings.event_revision = active.settings.event_revision;
            }
        }
        let enabled = settings.interval.is_some();
        let event_enabled = settings.event_turns;
        let active = Some(ActiveCheckinSettings {
            session_id: session_id.to_owned(),
            settings,
        });
        if previous != active {
            self.checkin_settings.send_replace(active);
        }
        let periodic_changed = self.periodic_turns.swap(enabled, Ordering::Relaxed) != enabled;
        let event_changed =
            self.event_turns.swap(event_enabled, Ordering::Relaxed) != event_enabled;
        if periodic_changed || event_changed {
            let effects = session.automatic_turns_changed(&self.session_context());
            for effect in effects {
                self.perform(effect);
            }
        }
        true
    }

    pub(crate) fn refresh_checkin_settings(&self) {
        self.checkin_settings.send_modify(|_| {});
    }

    pub(crate) fn subscribe_checkin_settings(
        &self,
    ) -> watch::Receiver<Option<ActiveCheckinSettings>> {
        self.checkin_settings.subscribe()
    }

    pub(crate) async fn set_checkin_interval(
        self: &Arc<Self>,
        expected_session: &str,
        interval: Option<u32>,
    ) -> Result<(), String> {
        let lifecycle = self.lifecycle.borrow().clone();
        let session_id = lifecycle
            .session_id
            .filter(|_| lifecycle.state == LifecycleState::MapLoaded)
            .ok_or_else(|| "A fortress must be loaded to configure check-ins.".to_owned())?;
        if session_id != expected_session {
            return Err(
                "The fortress changed; refresh the check-in setting and try again.".to_owned(),
            );
        }

        let query_session = session_id.clone();
        let settings = self
            .game_state
            .run(move |game| game.set_checkin_interval(&query_session, interval))
            .await?;
        if self.lifecycle.borrow().state != LifecycleState::MapLoaded
            || self.lifecycle.borrow().session_id.as_deref() != Some(&session_id)
        {
            return Err("The fortress changed while saving check-in settings.".to_owned());
        }
        if self.apply_checkin_settings(&session_id, settings) {
            Ok(())
        } else {
            Err("The fortress or check-in settings changed while saving. Try again.".to_owned())
        }
    }

    pub(crate) async fn set_checkin_event_turns(
        self: &Arc<Self>,
        expected_session: &str,
        enabled: bool,
    ) -> Result<(), String> {
        let lifecycle = self.lifecycle.borrow().clone();
        if lifecycle.state != LifecycleState::MapLoaded
            || lifecycle.session_id.as_deref() != Some(expected_session)
        {
            return Err("The fortress changed; refresh the check-in setting and try again.".into());
        }
        let session_id = expected_session.to_owned();
        let query_session = session_id.clone();
        let settings = self
            .game_state
            .run(move |game| game.set_checkin_event_turns(&query_session, enabled))
            .await?;
        if self.apply_checkin_settings(&session_id, settings) {
            Ok(())
        } else {
            Err("The fortress or check-in settings changed while saving. Try again.".into())
        }
    }

    pub(crate) async fn save_fortress_settings(
        self: &Arc<Self>,
        expected_session: &str,
        persona_id: &str,
        event_enabled: bool,
        periodic_enabled: bool,
    ) -> Result<(), String> {
        let lifecycle = self.lifecycle.borrow().clone();
        let settings = self.checkin_settings.borrow().clone();
        let settings = settings
            .filter(|settings| {
                lifecycle.state == LifecycleState::MapLoaded
                    && lifecycle.session_id.as_deref() == Some(expected_session)
                    && settings.session_id == expected_session
            })
            .ok_or_else(|| "The fortress changed; reopen its settings.".to_owned())?;
        let current_persona = lifecycle.fortress_persona_id.as_deref().unwrap_or("");
        let persona_changed = current_persona != persona_id;
        if persona_changed {
            let (personas, _) = self.ai.configurations.list_personas()?;
            if !persona_id.is_empty() && !personas.iter().any(|persona| persona.id == persona_id) {
                return Err("Choose an existing Persona.".to_owned());
            }
        }
        if !persona_changed
            && settings.settings.event_turns == event_enabled
            && settings.settings.interval.is_some() == periodic_enabled
        {
            return Ok(());
        }
        let session_id = expected_session.to_owned();
        let query_session = session_id.clone();
        let selected_persona = (!persona_id.is_empty()).then(|| persona_id.to_owned());
        let query_persona = persona_id.to_owned();
        let saved = self
            .game_state
            .run(move |game| {
                game.save_fortress_settings(
                    &query_session,
                    &query_persona,
                    event_enabled,
                    periodic_enabled,
                )
            })
            .await?;
        let mut same_session = false;
        self.lifecycle.send_if_modified(|status| {
            if status.state != LifecycleState::MapLoaded
                || status.session_id.as_deref() != Some(&session_id)
            {
                false
            } else {
                same_session = true;
                if status.fortress_persona_id == selected_persona {
                    false
                } else {
                    status.fortress_persona_id = selected_persona;
                    true
                }
            }
        });
        if !same_session || !self.apply_checkin_settings(&session_id, saved) {
            return Err("The fortress changed while saving its settings.".to_owned());
        }
        Ok(())
    }

    /// Processes the queue by turning its items into session events and firing
    /// the session's work. The session decides when the AI gets a turn: right
    /// away for player input or urgent announcements (if event turns are on),
    /// and on polled game-time check-ins (if periodic turns are on). After an AI
    /// failure, automatic turns stop until the player resumes and sends a
    /// message, so a broken configuration cannot flood the chat or burn
    /// requests.
    pub async fn run_companion_worker(self: Arc<CompanionApp>) {
        let mut interactive_rx = match self.interactive_event_receiver.lock().unwrap().take() {
            Some(receiver) => receiver,
            None => {
                tracing::error!(
                    "Could not start companion worker because no interactive event receiver is available"
                );
                return;
            }
        };
        let mut normal_rx = match self.normal_event_receiver.lock().unwrap().take() {
            Some(receiver) => receiver,
            None => {
                tracing::error!(
                    "Could not start companion worker because no event receiver is available"
                );
                return;
            }
        };
        let mut lifecycle_rx = match self.lifecycle_event_receiver.lock().unwrap().take() {
            Some(receiver) => receiver,
            None => {
                tracing::error!(
                    "Could not start companion worker because no lifecycle event receiver is available"
                );
                return;
            }
        };
        let mut knowledge_changed = self.knowledge_changed.subscribe();
        let mut restoring_chat: Option<PendingChatRestore> = None;
        let mut next_save_id = 0;
        let mut save_in_flight: Option<u64> = None;
        let mut pending_save: Option<ChatSaveRequest> = None;
        let mut deferred_checkin: Option<ExternalEvent> = None;
        let mut deferred_urgent: Option<ExternalEvent> = None;
        // Retain the first non-signal encountered while collecting a batch.
        let mut pending_normal: Option<ExternalEvent> = None;
        let mut pending_interactive = VecDeque::new();
        let mut interactive_burst = 0;
        loop {
            if restoring_chat.is_none()
                && self.lifecycle.borrow().state == LifecycleState::MapLoaded
            {
                self.deliver_pending_knowledge();
            }
            let restore_retry_at = restoring_chat.as_ref().and_then(|restore| restore.retry_at);
            let normal_waiting = pending_normal.is_some() || !normal_rx.is_empty();
            tokio::select! {
                biased;
                item = lifecycle_rx.recv(), if !lifecycle_rx.is_closed() => match item {
                    Some(item) => {
                        let item = match item {
                            ExternalEvent::ChatRestoreLifecycle { generation, session_id, snapshot } => {
                                // An obsolete restore must not change the active lifecycle.
                                if !restoring_chat.as_ref().is_some_and(|restore|
                                    restore.generation == generation && restore.session_id == session_id
                                ) {
                                    continue;
                                }
                                ExternalEvent::Lifecycle(LifecycleEvent::Snapshot(snapshot))
                            }
                            item => item,
                        };
                        let mut discarded_user_inputs = Vec::new();
                        if self.is_new_fortress_event(&item) {
                            let ExternalEvent::Lifecycle(LifecycleEvent::Snapshot(snapshot)) = &item else {
                                unreachable!()
                            };
                            let target_session_id = snapshot.session_id.clone().expect("new fortress has a session ID");
                            let previous_session_id = self.lifecycle.borrow().session_id.clone();
                            let pending_requests =
                                self.session.lock().unwrap().pending_user_requests();
                            // Replay requests on a same-session reload; otherwise
                            // report their text so the player can resend it.
                            if previous_session_id.as_deref()
                                != Some(target_session_id.as_str())
                            {
                                discarded_user_inputs.extend(pending_requests);
                            } else {
                                for text in pending_requests.into_iter().rev() {
                                    pending_interactive.push_front(ExternalEvent::UserInput {
                                        text,
                                        session_id: Some(target_session_id.clone()),
                                    });
                                }
                            }
                            if !restoring_chat.as_ref().is_some_and(|restore| restore.session_id == target_session_id) {
                                let mut dropped = usize::from(pending_normal.take().is_some());
                                while normal_rx.try_recv().is_ok() {
                                    dropped += 1;
                                }
                                let mut queued_interactive: Vec<_> =
                                    pending_interactive.drain(..).collect();
                                queued_interactive.extend(iter::from_fn(|| {
                                    interactive_rx.try_recv().ok()
                                }));
                                for queued in queued_interactive {
                                    match queued {
                                        ExternalEvent::UserInput { text, session_id }
                                            if session_id.as_deref()
                                                == Some(target_session_id.as_str()) =>
                                        {
                                            pending_interactive.push_back(ExternalEvent::UserInput {
                                                text,
                                                session_id,
                                            });
                                        }
                                        ExternalEvent::UserInput { text, .. } => {
                                            dropped += 1;
                                            discarded_user_inputs.push(text);
                                        }
                                        _ => dropped += 1,
                                    }
                                }
                                debug!(
                                    dropped,
                                        discarded_user_inputs = discarded_user_inputs.len(),
                                    "Dropped queued external events for a new fortress"
                                );
                            }
                            restoring_chat = Some(PendingChatRestore {
                                generation: self.lifecycle_generation.load(Ordering::Relaxed) + 1,
                                session_id: target_session_id,
                                retry_at: None,
                                warned: false,
                            });
                            pending_save = None;
                            deferred_checkin = None;
                            deferred_urgent = None;
                        }
                        match item {
                            ExternalEvent::ChatStateLoaded { generation, session_id, result } => {
                                // Restore only the current fortress; keep inputs
                                // gated and retry if installation fails.
                                if let Some(restore) = restoring_chat.as_mut().filter(|restore|
                                    restore.generation == generation && restore.session_id == session_id
                                ) {
                                    let lifecycle = self.lifecycle.borrow();
                                    let current = lifecycle.state == LifecycleState::MapLoaded
                                        && lifecycle.session_id.as_deref() == Some(&session_id);
                                    drop(lifecycle);
                                    if self.finish_chat_restore(generation, &session_id, result, !restore.warned) {
                                        restoring_chat = None;
                                    } else {
                                        restore.warned |= current;
                                        restore.retry_at = Some(Instant::now() + CHAT_RESTORE_RETRY_INTERVAL);
                                    }
                                }
                            }
                            ExternalEvent::ChatStateSaveRequested(request) => {
                                // Never write before restoration; keep only the
                                // latest snapshot while another save is in flight.
                                if restoring_chat.is_some() && self.chat_save_request_is_current(&request) {
                                    self.notifier.notify(DisplayMessage::new(
                                        DisplayMessageKind::Warning,
                                        "Companion chat state was not saved because the previous state has not been restored yet.",
                                    ));
                                } else if self.chat_save_request_is_current(&request) {
                                    if save_in_flight.is_some() {
                                        debug!(
                                            replacing_pending = pending_save.is_some(),
                                            "Coalescing pending chat state save"
                                        );
                                        pending_save = Some(request);
                                    } else {
                                        let save_id = next_save_id;
                                        next_save_id += 1;
                                        save_in_flight = Some(save_id);
                                        self.start_chat_save(save_id, request);
                                    }
                                }
                            }
                            ExternalEvent::ChatStateSaved {
                                save_id,
                                generation,
                                session_id,
                                state,
                                result,
                            } => {
                                // A late save must not update a replacement session,
                                // but its completion still releases the save slot.
                                if save_in_flight != Some(save_id) {
                                    debug!(save_id, "Ignoring unexpected chat save completion");
                                    continue;
                                }
                                save_in_flight = None;
                                let save_success = result.is_ok();
                                debug!(
                                    save_id,
                                    generation,
                                    success = save_success,
                                    pending_save = pending_save.is_some(),
                                    "Chat state save completed"
                                );
                                if generation
                                    == self.lifecycle_generation.load(Ordering::Relaxed)
                                    && self.lifecycle.borrow().session_id.as_deref() == Some(&session_id)
                                {
                                    self.dispatch(|session, _| session.chat_state_saved(state, save_success));
                                    if let Err(error) = result {
                                        self.notifier.notify(DisplayMessage::new(
                                            DisplayMessageKind::Warning,
                                            format!(
                                                "Companion chat state was not saved with the fortress. {error}"
                                            ),
                                        ));
                                    }
                                }
                                if let Some(request) = pending_save
                                    .take_if(|request| self.chat_save_request_is_current(request))
                                {
                                    let save_id = next_save_id;
                                    next_save_id += 1;
                                    save_in_flight = Some(save_id);
                                    self.start_chat_save(save_id, request);
                                }
                            }
                            item => {
                                self.handle_external_event(item).await;
                                for text in discarded_user_inputs {
                                    self.notify_discarded_user_input(text);
                                }
                            }
                        }
                    },
                    None => break,
                },
                _ = async {}, if restoring_chat.is_none()
                    && self.lifecycle.borrow().state == LifecycleState::MapLoaded
                    && (deferred_checkin.is_some() || deferred_urgent.is_some()) => {
                    if let Some(item) = deferred_checkin.take().or_else(|| deferred_urgent.take()) {
                        self.handle_external_event(item).await;
                    }
                },
                item = async {
                    match pending_interactive.pop_front() {
                        Some(item) => Some(item),
                        None => interactive_rx.recv().await,
                    }
                }, if restoring_chat.is_none()
                    && (interactive_burst < INTERACTIVE_BURST_LIMIT || !normal_waiting) => match item {
                    Some(item) => {
                        interactive_burst = if !normal_waiting {
                            0
                        } else {
                            interactive_burst + 1
                        };
                        match item {
                            ExternalEvent::UserInput { text, session_id }
                                if chat_commands::ChatCommand::parse(&text).is_none()
                                    && self.user_input_is_current(&session_id)
                                    && self.lifecycle.borrow().state == LifecycleState::MapLoaded
                                    && pending_normal.is_none() => {
                                // Batch only the leading game signals with real
                                // player text; commands and other normal work keep their order.
                                let mut signals = Vec::new();
                                // Do not wait for, or chase, signals arriving after this snapshot.
                                for _ in 0..normal_rx.len() {
                                    match normal_rx.try_recv() {
                                        Ok(signal @ (ExternalEvent::UrgentAnnouncement { .. }
                                            | ExternalEvent::PeriodicCheckDue { .. })) => signals.push(signal),
                                        Ok(other) => {
                                            pending_normal = Some(other);
                                            break;
                                        }
                                        Err(_) => break,
                                    }
                                }
                                if !signals.is_empty() {
                                    interactive_burst = 0;
                                }
                                self.handle_player_with_game_signals(text, signals);
                            }
                            item => self.handle_external_event(item).await,
                        }
                    }
                    None => break,
                },
                item = async {
                    match pending_normal.take() {
                        Some(item) => Some(item),
                        None => normal_rx.recv().await,
                    }
                }, if restoring_chat.is_none() => match item {
                    Some(item @ ExternalEvent::PeriodicCheckDue { .. })
                        if self.lifecycle.borrow().state == LifecycleState::Unreachable => {
                            // Keep the latest check-in for revalidation on reconnection.
                            interactive_burst = 0;
                            deferred_checkin = Some(item);
                        }
                    Some(ExternalEvent::UrgentAnnouncement { session_id, id })
                        if self.lifecycle.borrow().state == LifecycleState::Unreachable => {
                            // Coalesce urgent signals per session while offline.
                            interactive_burst = 0;
                            match &mut deferred_urgent {
                                Some(ExternalEvent::UrgentAnnouncement { session_id: previous_session, id: previous_id })
                                    if previous_session == &session_id => *previous_id = (*previous_id).max(id),
                                _ => deferred_urgent = Some(ExternalEvent::UrgentAnnouncement { session_id, id }),
                            }
                        }
                    Some(item) => {
                        interactive_burst = 0;
                        self.handle_external_event(item).await;
                    }
                    None => break,
                },
                changed = knowledge_changed.changed(), if restoring_chat.is_none()
                    && self.lifecycle.borrow().state == LifecycleState::MapLoaded => {
                    if changed.is_err() {
                        tracing::error!("Knowledge update channel closed.");
                        break;
                    }
                },
                _ = async { sleep_until(restore_retry_at.expect("restore retry deadline is present")).await },
                    if restore_retry_at.is_some() => {
                    if let Some(restore) = restoring_chat.as_mut() {
                        let lifecycle = self.lifecycle.borrow();
                        if lifecycle.state == LifecycleState::MapLoaded && lifecycle.session_id.as_deref() == Some(&restore.session_id) {
                            restore.retry_at = None;
                            self.start_chat_restore(restore.generation, restore.session_id.clone());
                        } else {
                            restore.retry_at = Some(Instant::now() + CHAT_RESTORE_RETRY_INTERVAL);
                        }
                    }
                }
            }
        }
    }

    fn is_new_fortress_event(&self, item: &ExternalEvent) -> bool {
        let ExternalEvent::Lifecycle(LifecycleEvent::Snapshot(snapshot)) = item else {
            return false;
        };
        self.snapshot_starts_new_session(snapshot)
    }

    fn snapshot_starts_new_session(&self, snapshot: &LifecycleSnapshot) -> bool {
        let Some(session_id) = snapshot.session_id.as_ref().filter(|_| snapshot.map_loaded) else {
            return false;
        };
        let lifecycle = self.lifecycle.borrow();
        lifecycle.session_id.as_ref() != Some(session_id)
            || matches!(
                lifecycle.state,
                LifecycleState::Initialized | LifecycleState::WorldLoaded
            )
    }

    fn chat_save_request_is_current(&self, request: &ChatSaveRequest) -> bool {
        self.lifecycle_generation.load(Ordering::Relaxed) == request.generation
            && self.lifecycle.borrow().state == LifecycleState::MapLoaded
            && self.lifecycle.borrow().session_id.as_deref() == Some(&request.session_id)
    }

    fn user_input_is_current(&self, session_id: &Option<String>) -> bool {
        self.lifecycle.borrow().session_id.as_ref() == session_id.as_ref()
    }

    fn notify_discarded_user_input(&self, text: String) {
        self.notifier.notify(DisplayMessage::new(
            DisplayMessageKind::Warning,
            format!(
                "Your message was not processed because the fortress changed. Resend it if it is still relevant:\n\n{text}"
            ),
        ));
    }

    fn urgent_announcement_is_current(&self, session_id: &str, id: i64) -> bool {
        let lifecycle = self.lifecycle.borrow();
        let current = lifecycle.state == LifecycleState::MapLoaded
            && lifecycle.session_id.as_deref() == Some(session_id);
        if !current {
            tracing::warn!(
                announcement_id = id,
                "Discarded an urgent announcement from an obsolete fortress session."
            );
        }
        current
    }

    fn checkin_is_current(&self, session_id: &str, revision: u32) -> bool {
        let lifecycle = self.lifecycle.borrow();
        let settings = self.checkin_settings.borrow();
        let current = lifecycle.state == LifecycleState::MapLoaded
            && lifecycle.session_id.as_deref() == Some(session_id)
            && settings.as_ref().is_some_and(|active| {
                active.session_id == session_id
                    && active.settings.revision == revision
                    && active.settings.interval.is_some()
            });
        if !current {
            tracing::debug!("Discarded an obsolete periodic check-in.");
        }
        current
    }

    fn handle_player_with_game_signals(
        self: &Arc<Self>,
        text: String,
        signals: Vec<ExternalEvent>,
    ) {
        let id = self.notifier.notify(
            DisplayMessage::new(DisplayMessageKind::User, &text)
                .with_input_state(InputState::Pending),
        );
        self.update_session(|session, context| {
            let mut urgent_id: Option<i64> = None;
            let mut checkin_date = None;
            for signal in signals {
                match signal {
                    ExternalEvent::UrgentAnnouncement { session_id, id }
                        if self.urgent_announcement_is_current(&session_id, id) =>
                    {
                        urgent_id = Some(urgent_id.map_or(id, |previous| previous.max(id)));
                    }
                    ExternalEvent::PeriodicCheckDue {
                        session_id,
                        revision,
                        game_date,
                    } if self.checkin_is_current(&session_id, revision) => {
                        checkin_date = Some(game_date);
                    }
                    ExternalEvent::UrgentAnnouncement { .. }
                    | ExternalEvent::PeriodicCheckDue { .. } => {}
                    _ => unreachable!("only game signals are collected for player turns"),
                }
            }
            (
                (),
                session.handle_player_with_signals(context, text, id, urgent_id, checkin_date),
            )
        });
    }

    async fn handle_external_event(self: &Arc<Self>, item: ExternalEvent) {
        match item {
            ExternalEvent::Lifecycle(LifecycleEvent::Unreachable) => {
                // Avoid completing hidden work against an unreachable game,
                // without discarding visible in-flight requests.
                self.dispatch(|session, _| session.discard_unnotified_work());
                self.mark_lifecycle_unreachable();
            }
            ExternalEvent::Lifecycle(LifecycleEvent::Snapshot(snapshot)) => {
                // Unloading cancels hidden work; loading a new session also
                // resets fortress-scoped state before restoring its snapshot.
                let is_new_fortress = self.snapshot_starts_new_session(&snapshot);
                if !snapshot.map_loaded
                    && self.lifecycle.borrow().state == LifecycleState::MapLoaded
                {
                    self.dispatch(|session, _| session.discard_unnotified_work());
                }
                if is_new_fortress {
                    {
                        let mut session = self.session.lock().unwrap();
                        session.reset_for_fortress();
                        self.chat_state.send_replace(session.chat_state());
                        *self.next_note_id.lock().unwrap() = Arc::new(AtomicU64::new(1));
                    }
                    self.history.clear();
                    self.rollback_floor.send_replace(None);
                }
                let session_id = snapshot.session_id.clone();
                self.update_lifecycle_snapshot(snapshot);
                if let (true, Some(session_id)) = (is_new_fortress, session_id) {
                    let generation = self.lifecycle_generation.fetch_add(1, Ordering::Relaxed) + 1;
                    self.start_chat_restore(generation, session_id);
                }
            }
            ExternalEvent::ChatStateLoaded { .. } | ExternalEvent::ChatRestoreLifecycle { .. } => {
                unreachable!("chat restore events are coordinated by the worker loop")
            }
            ExternalEvent::Orient => {
                // Orientation is hidden and only starts when the game is ready.
                self.perform_orient();
            }
            ExternalEvent::UserInput { text, session_id } => {
                // Recheck the session after queueing; commands bypass AI turns.
                if !self.user_input_is_current(&session_id) {
                    self.notify_discarded_user_input(text);
                    return;
                }
                if let Some(command) = chat_commands::ChatCommand::parse(&text) {
                    self.notifier
                        .notify(DisplayMessage::new(DisplayMessageKind::Diagnostic, &text));
                    run_chat_command(self, command).await;
                    return;
                }
                let id = self.notifier.notify(
                    DisplayMessage::new(DisplayMessageKind::User, &text)
                        .with_input_state(InputState::Pending),
                );
                self.dispatch(|session, context| session.user_request(context, text, Some(id)));
            }
            ExternalEvent::UrgentAnnouncement { session_id, id } => {
                // The fortress may have changed since the signal was queued.
                if self.urgent_announcement_is_current(&session_id, id) {
                    self.dispatch(|session, context| session.urgent_announcement(context, id));
                }
            }
            ExternalEvent::PeriodicCheckDue {
                session_id,
                revision,
                game_date,
            } => {
                // Validate while holding the session lock so settings changes
                // cannot race admission of the check-in.
                self.update_session(|session, context| {
                    if self.checkin_is_current(&session_id, revision) {
                        ((), session.periodic_check_due(context, game_date))
                    } else {
                        ((), Vec::new())
                    }
                });
            }
            ExternalEvent::ChatStateSaveRequested(_) | ExternalEvent::ChatStateSaved { .. } => {
                unreachable!("chat save events are coordinated by the worker loop")
            }
        }
    }

    fn start_chat_restore(self: &Arc<Self>, generation: u64, session_id: String) {
        let this = self.clone();
        let knowledge = self.ai.knowledge.clone();
        let query_session_id = session_id.clone();
        let read_only = self.read_only;
        tokio::spawn(async move {
            let outcome = this
                .game_state
                .run(move |game| {
                    let result = (|| {
                        let saved = game.load_chat_state(&query_session_id)?;
                        let current_game_date = game.game_date()?;
                        let (state, needs_save) =
                            prepare_knowledge_baseline(saved, &current_game_date, &knowledge)?;
                        if needs_save && !read_only {
                            game.save_chat_state(&query_session_id, &state.state)?;
                        }
                        Ok(Some(state))
                    })();
                    let lifecycle = result.is_err().then(|| game.query_lifecycle());
                    Ok((result, lifecycle))
                })
                .await;
            let (result, lifecycle) = match outcome {
                Ok(outcome) => outcome,
                Err(error) => (Err(error), None),
            };
            if let Some(lifecycle) = lifecycle {
                match lifecycle {
                    Ok(snapshot)
                        if !snapshot.map_loaded
                            || snapshot.session_id.as_deref() != Some(&session_id) =>
                    {
                        if let Err(error) = this.report_chat_restore_lifecycle(
                            generation,
                            session_id.clone(),
                            snapshot,
                        ) {
                            tracing::warn!(
                                "Could not report lifecycle after chat restore failure: {error}"
                            );
                        }
                    }
                    Ok(_) => {}
                    Err(error) => tracing::warn!(
                        "Could not recheck lifecycle after chat restore failure: {error}"
                    ),
                }
            }
            let _ = this.report_chat_state_loaded(generation, session_id, result);
        });
    }

    fn start_chat_save(self: &Arc<Self>, save_id: u64, request: ChatSaveRequest) {
        debug!(
            save_id,
            generation = request.generation,
            history_messages = request.state.history.len(),
            note_count = request.state.notes.iter().count(),
            next_note_id = request.state.next_note_id,
            "Starting chat state save"
        );
        let this = self.clone();
        tokio::spawn(async move {
            let state = request.state;
            let saved_state = state.clone();
            let session_id = request.session_id;
            let generation = request.generation;
            let result = this
                .game_state
                .run({
                    let session_id = session_id.clone();
                    move |game| {
                        let game_date = game.game_date()?;
                        let snapshot = state.to_snapshot_json(&game_date)?;
                        debug!(
                            save_id,
                            snapshot_bytes = snapshot.len(),
                            "Serialized chat state for saving"
                        );
                        game.save_chat_state(&session_id, &snapshot)
                    }
                })
                .await;
            let _ =
                this.report_chat_state_saved(save_id, generation, session_id, saved_state, result);
        });
    }

    fn finish_chat_restore(
        self: &Arc<Self>,
        generation: u64,
        session_id: &str,
        result: Result<Option<LoadedChatState>, String>,
        notify_failure: bool,
    ) -> bool {
        if generation != self.lifecycle_generation.load(Ordering::Relaxed)
            || self.lifecycle.borrow().session_id.as_deref() != Some(session_id)
            || self.lifecycle.borrow().state != LifecycleState::MapLoaded
        {
            debug!(
                "Ignoring stale chat restore completion for session {session_id}, generation {generation}."
            );
            return false;
        }

        let mut initial_urgent_cursor = None;
        let result = match result {
            Ok(None) => {
                tracing::info!(
                    generation,
                    session_id,
                    "No saved companion chat state was found for fortress"
                );
                self.notifier.notify(DisplayMessage::new(
                    DisplayMessageKind::Status,
                    "No saved companion chat state was found for this fortress.",
                ));
                self.ai.knowledge.versions().map(|versions| {
                    self.session
                        .lock()
                        .unwrap()
                        .set_knowledge_versions(versions);
                })
            }
            Ok(Some(saved)) => match ai::PersistedChatState::from_snapshot_json(&saved.state) {
                Ok((state, saved_game_date)) => {
                    let newest_urgent = state.newest_processed_urgent_announcement_id;
                    initial_urgent_cursor = newest_urgent;
                    let newest_mundane = state.newest_processed_mundane_announcement_id;
                    tracing::info!(
                        generation,
                        history_messages = state.history.len(),
                        summary_bytes = state.history.summary().len(),
                        note_count = state.notes.iter().count(),
                        next_note_id = state.next_note_id,
                        snapshot_bytes = saved.state.len(),
                        "Restored chat state"
                    );
                    let replay: Vec<(bool, String)> = state
                        .history
                        .recent_visible_messages(RESTORED_MESSAGE_LIMIT)
                        .into_iter()
                        .map(|message| (message.from_player, message.text.to_owned()))
                        .collect();
                    let restored = {
                        let mut session = self.session.lock().unwrap();
                        let versions = state
                            .knowledge_versions
                            .map(Ok)
                            .unwrap_or_else(|| self.ai.knowledge.versions());
                        versions.and_then(|versions| {
                            if !saved.newly_initialized {
                                session.restore_chat_state(
                                    state.history,
                                    state.notes,
                                    saved_game_date.clone(),
                                    saved.current_game_date.clone(),
                                )?;
                            }
                            session.restore_announcement_progress(newest_urgent, newest_mundane);
                            session.set_knowledge_versions(versions);
                            Ok(())
                        })
                    };
                    restored.map(|()| {
                        self.next_note_id
                            .lock()
                            .unwrap()
                            .store(state.next_note_id, Ordering::Relaxed);
                        if !saved.newly_initialized {
                            for (from_player, text) in replay {
                                let kind = if from_player {
                                    DisplayMessageKind::User
                                } else {
                                    DisplayMessageKind::Companion
                                };
                                self.notifier.notify(DisplayMessage::new(kind, text));
                            }
                        }
                        let message = if saved.newly_initialized {
                            "No saved companion chat state was found for this fortress.".to_owned()
                        } else {
                            format!(
                                "Restored companion chat state saved at game date {saved_game_date}; current game date is {}.",
                                saved.current_game_date
                            )
                        };
                        self.notifier.notify(DisplayMessage::new(DisplayMessageKind::Status, message));
                    }).map_err(|error| format!("Saved companion chat state could not be restored: {error}"))
                }
                Err(error) => Err(format!(
                    "Saved companion chat state could not be restored: {error}"
                )),
            },
            Err(error) => Err(format!(
                "Saved companion chat state could not be loaded: {error}"
            )),
        };
        if let Err(error) = result {
            tracing::warn!(error = %error, "Could not restore chat state");
            if notify_failure {
                self.notifier.notify(DisplayMessage::new(
                    DisplayMessageKind::Warning,
                    format!(
                        "{error} AI processing is waiting; DFCompanion will retry automatically."
                    ),
                ));
            }
            return false;
        }
        self.deliver_pending_knowledge();
        self.perform_orient();
        *self.signal_cursor.lock().unwrap() = Some(SignalCursor {
            session_id: session_id.to_owned(),
            last_read: initial_urgent_cursor,
            warned_gap: false,
            paused: None,
        });
        true
    }

    fn perform_orient(self: &Arc<Self>) {
        if self.has_active_configuration()
            && self.lifecycle.borrow().state == LifecycleState::MapLoaded
        {
            debug!("Queuing automatic fortress orientation after chat restore");
            // The orientation prompt is not shown to the player, so it has no
            // notification.
            self.dispatch(|session, context| {
                session.startup_orientation(context, ORIENT_MESSAGE.to_owned())
            });
        }
    }

    pub(crate) fn pending_user_message_count(&self) -> usize {
        self.session.lock().unwrap().pending_request_count()
    }

    pub(crate) fn pending_report_count(&self) -> usize {
        self.session.lock().unwrap().pending_report_count()
    }

    pub(crate) fn inspection_notes(&self) -> crate::notes::Notes {
        self.session.lock().unwrap().notes().clone()
    }

    /// Clears the blocked state. Returns whether chat was blocked.
    pub(crate) fn resume_if_blocked(self: &Arc<Self>) -> bool {
        self.update_session(|session, _| {
            let blocked = session.chat_state() == ChatState::Blocked;
            (blocked, session.resume())
        })
    }

    /// Rolls the AI conversation back to just before the turn containing
    /// `target`, truncating the notification log at the same point. Returns the
    /// combined editor text (dropped user requests ahead of `editor_text`), or
    /// an error if `target` is no longer eligible.
    pub(crate) fn rollback(
        self: &Arc<Self>,
        target: NotificationId,
        editor_text: String,
    ) -> Result<String, String> {
        self.update_session(|session, context| session.rollback(context, target, editor_text))
    }
}

fn blocked_warning_message(reason: &str, pause_result: Result<bool, String>) -> String {
    let pause_message = match pause_result {
        Ok(true) => {
            "DFCompanion paused Dwarf Fortress because AI processing is blocked.".to_owned()
        }
        Ok(false) => {
            "Dwarf Fortress was already paused; DFCompanion did not change its pause state."
                .to_owned()
        }
        Err(error) => format!("DFCompanion could not pause Dwarf Fortress: {error}"),
    };
    format!("{reason} {pause_message}")
}

async fn run_chat_command(
    state: &Arc<CompanionApp>,
    command: Result<chat_commands::ChatCommand, String>,
) {
    match command {
        Ok(chat_commands::ChatCommand::Help) => {
            state.notifier.notify(DisplayMessage::new(
                DisplayMessageKind::Status,
                chat_commands::HELP,
            ));
        }
        Ok(chat_commands::ChatCommand::ClearHelp) => {}
        Ok(chat_commands::ChatCommand::CallTool { name, arguments }) => {
            let result = state.ai.call_tool(&name, arguments).await;
            let text = match format_tool_result(&result) {
                Ok(yaml) => format!("Tool {name} result:\n{yaml}"),
                Err(error) => format!(
                    "Could not format tool {name} result as YAML: {error}\nRaw result:\n{result}"
                ),
            };
            state
                .notifier
                .notify(DisplayMessage::new(DisplayMessageKind::Diagnostic, text));
        }
        Ok(chat_commands::ChatCommand::ListTools) => {
            state.notifier.notify(DisplayMessage::new(
                DisplayMessageKind::Diagnostic,
                ai_tools::describe_tools(),
            ));
        }
        Ok(chat_commands::ChatCommand::DescribeTool { name }) => {
            state.notifier.notify(DisplayMessage::new(
                DisplayMessageKind::Diagnostic,
                ai_tools::describe_tool(&name).unwrap_or_else(|error| error),
            ));
        }
        Ok(chat_commands::ChatCommand::ListNotes) => {
            let text = if state.lifecycle.borrow().state != LifecycleState::MapLoaded {
                "Notes are available only while a fortress is loaded.".to_owned()
            } else {
                let notes = state.session.lock().unwrap().notes().clone();
                if notes.iter().next().is_none() {
                    "No notes yet. Use /remember <text> to add one.".to_owned()
                } else {
                    notes
                        .iter()
                        .map(|note| {
                            let preview = note.text().lines().next().unwrap_or_default();
                            let preview: String = preview.chars().take(120).collect();
                            format!(
                                "{}{}: {preview}",
                                note.id(),
                                if note.append_only() {
                                    " (append-only)"
                                } else {
                                    ""
                                }
                            )
                        })
                        .collect::<Vec<_>>()
                        .join("\n")
                }
            };
            state
                .notifier
                .notify(DisplayMessage::new(DisplayMessageKind::Diagnostic, text));
        }
        Ok(chat_commands::ChatCommand::ShowNote { id }) => {
            let text = if state.lifecycle.borrow().state != LifecycleState::MapLoaded {
                "Notes are available only while a fortress is loaded.".to_owned()
            } else {
                let note = state.session.lock().unwrap().notes().find(&id).cloned();
                note.map_or_else(
                    || format!("Note {id} was not found."),
                    |note| format!("{}:\n{}", note.id(), note.text()),
                )
            };
            state
                .notifier
                .notify(DisplayMessage::new(DisplayMessageKind::Diagnostic, text));
        }
        Ok(chat_commands::ChatCommand::Remember { text }) => {
            if state.read_only {
                state.notifier.notify(DisplayMessage::new(
                    DisplayMessageKind::Warning,
                    "Notes cannot be saved in read-only mode.",
                ));
            } else if state.lifecycle.borrow().state != LifecycleState::MapLoaded {
                state.notifier.notify(DisplayMessage::new(
                    DisplayMessageKind::Warning,
                    "Notes can only be changed while a fortress is loaded.",
                ));
            } else {
                match state.allocate_note_id() {
                    Ok(id) => {
                        state.dispatch(|session, context| session.remember_note(context, id, text))
                    }
                    Err(error) => {
                        state
                            .notifier
                            .notify(DisplayMessage::new(DisplayMessageKind::Warning, error));
                    }
                }
            }
        }
        Ok(chat_commands::ChatCommand::Forget { id }) => {
            if state.read_only {
                state.notifier.notify(DisplayMessage::new(
                    DisplayMessageKind::Warning,
                    "Notes cannot be changed in read-only mode.",
                ));
            } else if state.lifecycle.borrow().state != LifecycleState::MapLoaded {
                state.notifier.notify(DisplayMessage::new(
                    DisplayMessageKind::Warning,
                    "Notes can only be changed while a fortress is loaded.",
                ));
            } else {
                state.dispatch(|session, context| session.forget_note(context, id));
            }
        }
        Err(error) => {
            state
                .notifier
                .notify(DisplayMessage::new(DisplayMessageKind::Diagnostic, error));
        }
    }
}

impl CompanionApp {
    fn allocate_note_id(&self) -> Result<String, String> {
        let id = self
            .next_note_id
            .lock()
            .unwrap()
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |next| {
                next.checked_add(1)
            })
            .map_err(|_| "The note ID space is exhausted.".to_owned())?;
        Ok(format!("n{id}"))
    }
}

/// Lays out tool output for reading.
fn format_tool_result(result: &str) -> Result<String, String> {
    let value: serde_json::Value =
        serde_json::from_str(result).map_err(|error| format!("invalid JSON: {error}"))?;
    serde_yaml_ng::to_string(&value).map_err(|error| format!("YAML serialization failed: {error}"))
}

#[cfg(test)]
pub(crate) mod tests;
