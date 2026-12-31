//! The background worker that turns queued external events into session work.

use std::collections::VecDeque;
use std::iter;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::sync::{mpsc, watch};
use tokio::time::{sleep_until, Instant};
use tracing::debug;

use super::{
    install::{AppInstallHost, InstallRequest},
    prepare_knowledge_baseline, run_chat_command, ChatSaveRequest, CompanionApp, ExternalEvent,
    GameObservation, LifecycleEvent, LoadedChatState, SignalCursor,
};
use crate::ai::PersistedChatState;
use crate::chat_commands;
use crate::game_state::{LifecycleSnapshot, LifecycleState};
use crate::notifications::{DisplayMessage, DisplayMessageKind, InputState};

pub(super) const INTERACTIVE_BURST_LIMIT: usize = 8;
const CHAT_RESTORE_RETRY_INTERVAL: Duration = Duration::from_secs(5);
/// Most recent messages with content replayed into the conversation pane when
/// a fortress's saved chat state is restored.
const RESTORED_MESSAGE_LIMIT: usize = 50;

pub(super) async fn run(app: Arc<CompanionApp>) {
    let Some(worker) = CompanionWorker::new(app) else {
        return;
    };
    worker.run().await;
}

fn take_receiver<T>(slot: &Mutex<Option<T>>, missing: &str) -> Option<T> {
    slot.lock().unwrap().take().or_else(|| {
        tracing::error!("Could not start companion worker because {missing} is not available");
        None
    })
}

/// Runs one installation request on a blocking task.
///
/// Examining and installing scripts takes several game round trips and disk
/// work, so it must not run on the conversation loop. The coordinator
/// serializes the requests it receives, so overlapping operations cannot
/// interleave.
/// Formats a game date for a player-facing status message.
///
/// Accepts any date form [`crate::df_time::Timestamp`] parses, including the
/// legacy `YYYY-MM-DD:T` text, and falls back to the original text if it cannot
/// be parsed so the status message is still shown.
fn friendly_game_date(value: &str) -> String {
    value
        .parse::<crate::df_time::Timestamp>()
        .map(|timestamp| timestamp.friendly_date().to_string())
        .unwrap_or_else(|_| value.to_owned())
}

/// Formats a real-world save time for a player-facing status message in local
/// time, for example `December 30, 2026 at 21:14`.
fn friendly_save_time(saved_at: &chrono::DateTime<chrono::Local>) -> String {
    saved_at.format("%B %-d, %Y at %H:%M").to_string()
}

pub(super) fn spawn_install_request(app: Arc<CompanionApp>, request: InstallRequest) {
    tokio::task::spawn_blocking(move || {
        let host = AppInstallHost(Arc::clone(&app));
        app.install.handle(request, &host);
    });
}

struct CompanionWorker {
    app: Arc<CompanionApp>,
    interactive_rx: mpsc::Receiver<ExternalEvent>,
    normal_rx: mpsc::Receiver<ExternalEvent>,
    lifecycle_rx: mpsc::UnboundedReceiver<ExternalEvent>,
    knowledge_changed: watch::Receiver<()>,
    restoring_chat: Option<PendingChatRestore>,
    saves: ChatSaveQueue,
    deferred: DeferredSignals,
    /// Retains the first non-signal encountered while collecting a batch.
    pending_normal: Option<ExternalEvent>,
    pending_interactive: VecDeque<ExternalEvent>,
    interactive_burst: usize,
}

struct PendingChatRestore {
    generation: u64,
    session_id: String,
    retry_at: Option<Instant>,
    warned: bool,
}

impl PendingChatRestore {
    fn matches(&self, generation: u64, session_id: &str) -> bool {
        self.generation == generation && self.session_id == session_id
    }
}

#[derive(Default)]
struct ChatSaveQueue {
    next_id: u64,
    in_flight: Option<u64>,
    pending: Option<ChatSaveRequest>,
}

impl ChatSaveQueue {
    /// Reserves the next save slot for `request`, returning its ID.
    fn start(&mut self, request: ChatSaveRequest) -> (u64, ChatSaveRequest) {
        let save_id = self.next_id;
        self.next_id += 1;
        self.in_flight = Some(save_id);
        (save_id, request)
    }

    /// Releases the save slot if `save_id` is the one in flight.
    fn complete(&mut self, save_id: u64) -> bool {
        if self.in_flight != Some(save_id) {
            return false;
        }
        self.in_flight = None;
        true
    }

    fn clear_pending(&mut self) {
        self.pending = None;
    }
}

#[derive(Default)]
struct DeferredSignals {
    checkin: Option<ExternalEvent>,
    urgent: Option<ExternalEvent>,
}

impl DeferredSignals {
    fn is_empty(&self) -> bool {
        self.checkin.is_none() && self.urgent.is_none()
    }

    fn defer_urgent(&mut self, session_id: String, id: i64) {
        match &mut self.urgent {
            Some(ExternalEvent::UrgentAnnouncement {
                session_id: previous_session,
                id: previous_id,
            }) if previous_session == &session_id => *previous_id = (*previous_id).max(id),
            _ => {
                self.urgent = Some(ExternalEvent::UrgentAnnouncement { session_id, id });
            }
        }
    }

    fn take_next(&mut self) -> Option<ExternalEvent> {
        self.checkin.take().or_else(|| self.urgent.take())
    }

    fn clear(&mut self) {
        self.checkin = None;
        self.urgent = None;
    }
}

/// Waits for the next interactive event, draining previously requeued items first.
async fn next_queued(
    queued: &mut VecDeque<ExternalEvent>,
    rx: &mut mpsc::Receiver<ExternalEvent>,
) -> Option<ExternalEvent> {
    match queued.pop_front() {
        Some(item) => Some(item),
        None => rx.recv().await,
    }
}

/// Returns the retained normal event before waiting for new ones.
async fn next_pending(
    pending: &mut Option<ExternalEvent>,
    rx: &mut mpsc::Receiver<ExternalEvent>,
) -> Option<ExternalEvent> {
    match pending.take() {
        Some(item) => Some(item),
        None => rx.recv().await,
    }
}

impl CompanionWorker {
    fn new(app: Arc<CompanionApp>) -> Option<Self> {
        let interactive_rx = take_receiver(
            &app.interactive_event_receiver,
            "no interactive event receiver",
        )?;
        let normal_rx = take_receiver(&app.normal_event_receiver, "no event receiver")?;
        let lifecycle_rx =
            take_receiver(&app.lifecycle_event_receiver, "no lifecycle event receiver")?;
        let knowledge_changed = app.knowledge_changed.subscribe();
        Some(Self {
            app,
            interactive_rx,
            normal_rx,
            lifecycle_rx,
            knowledge_changed,
            restoring_chat: None,
            saves: ChatSaveQueue::default(),
            deferred: DeferredSignals::default(),
            pending_normal: None,
            pending_interactive: VecDeque::new(),
            interactive_burst: 0,
        })
    }

    async fn run(mut self) {
        loop {
            if self.restoring_chat.is_none()
                && self.app.lifecycle.borrow().state == LifecycleState::MapLoaded
            {
                if !self.app.is_paused() {
                    let _ = self.app.ensure_budget_loaded().await;
                    self.app.enforce_budget_policy();
                }
                self.app.deliver_pending_knowledge();
            }
            let restore_retry_at = self
                .restoring_chat
                .as_ref()
                .and_then(|restore| restore.retry_at);
            let normal_waiting = self.pending_normal.is_some() || !self.normal_rx.is_empty();
            tokio::select! {
                biased;
                item = self.lifecycle_rx.recv(), if !self.lifecycle_rx.is_closed() => match item {
                    Some(item) => self.handle_priority_event(item).await,
                    None => break,
                },
                _ = std::future::ready(()), if self.restoring_chat.is_none()
                    && self.app.lifecycle.borrow().state == LifecycleState::MapLoaded
                    && !self.deferred.is_empty() => self.flush_deferred_signals().await,
                item = next_queued(&mut self.pending_interactive, &mut self.interactive_rx),
                    if self.restoring_chat.is_none()
                    && (self.interactive_burst < INTERACTIVE_BURST_LIMIT || !normal_waiting) => match item {
                    Some(item) => self.handle_interactive_event(item, normal_waiting).await,
                    None => break,
                },
                item = next_pending(&mut self.pending_normal, &mut self.normal_rx),
                    if self.restoring_chat.is_none() => match item {
                    Some(item) => self.handle_normal_event(item).await,
                    None => break,
                },
                changed = self.knowledge_changed.changed(), if self.restoring_chat.is_none()
                    && self.app.lifecycle.borrow().state == LifecycleState::MapLoaded => {
                    if changed.is_err() {
                        tracing::error!("Knowledge update channel closed.");
                        break;
                    }
                },
                _ = async {
                    sleep_until(restore_retry_at.expect("restore retry deadline is present")).await
                }, if restore_retry_at.is_some() => self.retry_chat_restore(),
            }
        }
    }

    async fn flush_deferred_signals(&mut self) {
        if let Some(item) = self.deferred.take_next() {
            self.app.handle_external_event(item).await;
        }
    }

    async fn handle_priority_event(&mut self, item: ExternalEvent) {
        let item = match item {
            ExternalEvent::ChatRestoreLifecycle {
                generation,
                session_id,
                snapshot,
            } => {
                // An obsolete restore must not change the active lifecycle.
                if !self
                    .restoring_chat
                    .as_ref()
                    .is_some_and(|restore| restore.matches(generation, &session_id))
                {
                    return;
                }
                ExternalEvent::Lifecycle(LifecycleEvent::Snapshot(snapshot))
            }
            item => item,
        };
        let mut discarded_user_inputs = Vec::new();
        if let ExternalEvent::Lifecycle(LifecycleEvent::Snapshot(snapshot)) = &item {
            if self.app.snapshot_starts_new_session(snapshot) {
                discarded_user_inputs = self.begin_new_fortress(snapshot);
            }
        }
        match item {
            ExternalEvent::ChatStateLoaded {
                generation,
                session_id,
                result,
            } => self.handle_chat_state_loaded(generation, &session_id, result),
            ExternalEvent::ChatStateSaveRequested(request) => {
                self.handle_chat_save_requested(request);
            }
            ExternalEvent::ChatStateSaved {
                save_id,
                generation,
                session_id,
                state,
                result,
            } => self.handle_chat_state_saved(save_id, generation, session_id, state, result),
            item => {
                self.app.handle_external_event(item).await;
                for text in discarded_user_inputs {
                    self.app.notify_discarded_user_input(text);
                }
            }
        }
    }

    /// Prepares the worker for a newly loaded fortress, returning player text
    /// that can no longer be delivered.
    fn begin_new_fortress(&mut self, snapshot: &LifecycleSnapshot) -> Vec<String> {
        let target_session_id = snapshot
            .session_id
            .clone()
            .expect("new fortress has a session ID");
        let mut discarded_user_inputs = Vec::new();
        let previous_session_id = self.app.lifecycle.borrow().session_id.clone();
        let pending_requests = self.app.session.lock().unwrap().pending_user_requests();
        // Replay requests on a same-session reload; otherwise
        // report their text so the player can resend it.
        if previous_session_id.as_deref() != Some(target_session_id.as_str()) {
            discarded_user_inputs.extend(pending_requests);
        } else {
            for text in pending_requests.into_iter().rev() {
                self.pending_interactive
                    .push_front(ExternalEvent::UserInput {
                        text,
                        session_id: Some(target_session_id.clone()),
                    });
            }
        }
        let already_restoring = self
            .restoring_chat
            .as_ref()
            .is_some_and(|restore| restore.session_id == target_session_id);
        if !already_restoring {
            self.discard_queued_events_for(&target_session_id, &mut discarded_user_inputs);
        }
        self.restoring_chat = Some(PendingChatRestore {
            generation: self.app.lifecycle_generation.load(Ordering::Relaxed) + 1,
            session_id: target_session_id,
            retry_at: None,
            warned: false,
        });
        self.saves.clear_pending();
        self.deferred.clear();
        discarded_user_inputs
    }

    /// Drops queued events that do not belong to the target fortress, keeping
    /// its pending player text.
    fn discard_queued_events_for(
        &mut self,
        target_session_id: &str,
        discarded_user_inputs: &mut Vec<String>,
    ) {
        let mut dropped = usize::from(self.pending_normal.take().is_some());
        while self.normal_rx.try_recv().is_ok() {
            dropped += 1;
        }
        let mut queued_interactive: Vec<_> = self.pending_interactive.drain(..).collect();
        queued_interactive.extend(iter::from_fn(|| self.interactive_rx.try_recv().ok()));
        for queued in queued_interactive {
            match queued {
                ExternalEvent::UserInput { text, session_id }
                    if session_id.as_deref() == Some(target_session_id) =>
                {
                    self.pending_interactive
                        .push_back(ExternalEvent::UserInput { text, session_id });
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

    fn handle_chat_state_loaded(
        &mut self,
        generation: u64,
        session_id: &str,
        result: Result<Option<LoadedChatState>, String>,
    ) {
        // Restore only the current fortress; keep inputs
        // gated and retry if installation fails.
        let Some(restore) = self
            .restoring_chat
            .as_mut()
            .filter(|restore| restore.matches(generation, session_id))
        else {
            return;
        };
        let current = {
            let lifecycle = self.app.lifecycle.borrow();
            lifecycle.state == LifecycleState::MapLoaded
                && lifecycle.session_id.as_deref() == Some(session_id)
        };
        if self
            .app
            .finish_chat_restore(generation, session_id, result, !restore.warned)
        {
            self.restoring_chat = None;
        } else {
            restore.warned |= current;
            restore.retry_at = Some(Instant::now() + CHAT_RESTORE_RETRY_INTERVAL);
        }
    }

    fn handle_chat_save_requested(&mut self, request: ChatSaveRequest) {
        // Never write before restoration; keep only the
        // latest snapshot while another save is in flight.
        if !self.app.chat_save_request_is_current(&request) {
            return;
        }
        if self.restoring_chat.is_some() {
            self.app.notifier.notify(DisplayMessage::new(
                DisplayMessageKind::Warning,
                "Companion chat state was not saved because the previous state has not been restored yet.",
            ));
        } else if self.saves.in_flight.is_some() {
            debug!(
                replacing_pending = self.saves.pending.is_some(),
                "Coalescing pending chat state save"
            );
            self.saves.pending = Some(request);
        } else {
            let (save_id, request) = self.saves.start(request);
            self.app.start_chat_save(save_id, request);
        }
    }

    fn handle_chat_state_saved(
        &mut self,
        save_id: u64,
        generation: u64,
        session_id: String,
        state: PersistedChatState,
        result: Result<(), String>,
    ) {
        // A late save must not update a replacement session,
        // but its completion still releases the save slot.
        if !self.saves.complete(save_id) {
            debug!(save_id, "Ignoring unexpected chat save completion");
            return;
        }
        let save_success = result.is_ok();
        debug!(
            save_id,
            generation,
            success = save_success,
            pending_save = self.saves.pending.is_some(),
            "Chat state save completed"
        );
        if generation == self.app.lifecycle_generation.load(Ordering::Relaxed)
            && self.app.lifecycle.borrow().session_id.as_deref() == Some(&session_id)
        {
            self.app
                .dispatch(|session, _| session.chat_state_saved(state, save_success));
            if let Err(error) = result {
                self.app.notifier.notify(DisplayMessage::new(
                    DisplayMessageKind::Warning,
                    format!("Companion chat state was not saved with the fortress. {error}"),
                ));
            }
        }
        if let Some(request) = self
            .saves
            .pending
            .take_if(|request| self.app.chat_save_request_is_current(request))
        {
            let (save_id, request) = self.saves.start(request);
            self.app.start_chat_save(save_id, request);
        }
    }

    async fn handle_interactive_event(&mut self, item: ExternalEvent, normal_waiting: bool) {
        self.interactive_burst = if !normal_waiting {
            0
        } else {
            self.interactive_burst + 1
        };
        match item {
            ExternalEvent::UserInput { text, session_id }
                if chat_commands::ChatCommand::parse(&text).is_none()
                    && self.app.user_input_is_current(&session_id)
                    && self.app.lifecycle.borrow().state == LifecycleState::MapLoaded
                    && self.pending_normal.is_none() =>
            {
                let signals = self.take_leading_game_signals();
                if !signals.is_empty() {
                    self.interactive_burst = 0;
                }
                self.app.handle_player_with_game_signals(text, signals);
            }
            item => self.app.handle_external_event(item).await,
        }
    }

    /// Collects the game signals at the head of the normal queue so they can
    /// share a player turn. Stops at the first other event and retains it.
    fn take_leading_game_signals(&mut self) -> Vec<ExternalEvent> {
        let mut signals = Vec::new();
        // Do not wait for, or chase, signals arriving after this snapshot.
        for _ in 0..self.normal_rx.len() {
            match self.normal_rx.try_recv() {
                Ok(
                    signal @ (ExternalEvent::UrgentAnnouncement { .. }
                    | ExternalEvent::PeriodicCheckDue { .. }),
                ) => signals.push(signal),
                Ok(other) => {
                    self.pending_normal = Some(other);
                    break;
                }
                Err(_) => break,
            }
        }
        signals
    }

    async fn handle_normal_event(&mut self, item: ExternalEvent) {
        match item {
            ExternalEvent::PeriodicCheckDue { .. }
                if self.app.lifecycle.borrow().state == LifecycleState::Unreachable =>
            {
                // Keep the latest check-in for revalidation on reconnection.
                self.interactive_burst = 0;
                self.deferred.checkin = Some(item);
            }
            ExternalEvent::UrgentAnnouncement { session_id, id }
                if self.app.lifecycle.borrow().state == LifecycleState::Unreachable =>
            {
                // Coalesce urgent signals per session while offline.
                self.interactive_burst = 0;
                self.deferred.defer_urgent(session_id, id);
            }
            item => {
                self.interactive_burst = 0;
                self.app.handle_external_event(item).await;
            }
        }
    }

    fn retry_chat_restore(&mut self) {
        if let Some(restore) = self.restoring_chat.as_mut() {
            let lifecycle = self.app.lifecycle.borrow();
            if lifecycle.state == LifecycleState::MapLoaded
                && lifecycle.session_id.as_deref() == Some(&restore.session_id)
            {
                restore.retry_at = None;
                self.app
                    .start_chat_restore(restore.generation, restore.session_id.clone());
            } else {
                restore.retry_at = Some(Instant::now() + CHAT_RESTORE_RETRY_INTERVAL);
            }
        }
    }
}

impl CompanionApp {
    pub(super) fn snapshot_starts_new_session(&self, snapshot: &LifecycleSnapshot) -> bool {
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

    pub(super) async fn handle_external_event(self: &Arc<Self>, item: ExternalEvent) {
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
            ExternalEvent::Install(request) => {
                spawn_install_request(Arc::clone(self), request);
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
                        let observation = game
                            .poll_signals(&query_session_id, None)
                            .map(|signals| GameObservation {
                                game_tick: Some(signals.game_tick),
                                paused: Some(signals.paused),
                                newest_mundane_id: signals.newest_mundane_id,
                            })
                            .unwrap_or_default();
                        let (mut state, needs_save) =
                            prepare_knowledge_baseline(saved, &current_game_date, &knowledge)?;
                        state.game = observation;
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

    pub(super) fn finish_chat_restore(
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
        let mut initial_game = GameObservation::default();
        let mut restored_saved_chat = false;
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
            Ok(Some(saved)) => {
                initial_game = saved.game.clone();
                match PersistedChatState::from_snapshot_json(&saved.state) {
                    Ok((state, saved_game_date)) => {
                        let newest_urgent = state.newest_processed_urgent_announcement_id;
                        initial_urgent_cursor = newest_urgent;
                        let newest_mundane = state.newest_processed_mundane_announcement_id;
                        let last_prompt_game_tick = state
                            .last_prompt_game_tick
                            .or_else(|| crate::game_state::game_date_to_tick(&saved_game_date));
                        tracing::info!(
                            generation,
                            history_messages = state.history.len(),
                            summary_bytes = state.history.summary().len(),
                            note_count = state.notes.iter().count(),
                            next_note_id = state.next_note_id,
                            snapshot_bytes = saved.state.len(),
                            "Restored chat state"
                        );
                        let replay = state
                            .history
                            .recent_display_messages(RESTORED_MESSAGE_LIMIT);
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
                                        last_prompt_game_tick,
                                    )?;
                                }
                                session
                                    .restore_announcement_progress(newest_urgent, newest_mundane);
                                session.set_knowledge_versions(versions);
                                Ok(())
                            })
                        };
                        restored
                            .map(|()| {
                                self.next_note_id
                                    .lock()
                                    .unwrap()
                                    .store(state.next_note_id, Ordering::Relaxed);
                                if !saved.newly_initialized {
                                    restored_saved_chat = true;
                                    for message in replay {
                                        self.notifier.notify(message);
                                    }
                                }
                                let message = if saved.newly_initialized {
                                    "No saved companion chat state was found for this fortress."
                                        .to_owned()
                                } else {
                                    let game_date = friendly_game_date(&saved_game_date);
                                    let fallback = format!(
                                        "Restored companion chat state saved at game date {game_date}."
                                    );
                                    match &saved.saved_at {
                                        Some(saved_at) => format!(
                                            "Restored companion chat state saved {}, game date {}.",
                                            friendly_save_time(saved_at),
                                            game_date
                                        ),
                                        None => fallback,
                                    }
                                };
                                self.notifier.notify(DisplayMessage::new(
                                    DisplayMessageKind::Status,
                                    message,
                                ));
                            })
                            .map_err(|error| {
                                format!("Saved companion chat state could not be restored: {error}")
                            })
                    }
                    Err(error) => Err(format!(
                        "Saved companion chat state could not be restored: {error}"
                    )),
                }
            }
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
        // Restored history is already visible, so continue without an
        // immediate orientation turn. Only a fresh fortress needs a greeting.
        if !restored_saved_chat {
            self.perform_orient();
        }
        *self.signal_cursor.lock().unwrap() = Some(SignalCursor {
            session_id: session_id.to_owned(),
            last_read: initial_urgent_cursor,
            warned_gap: false,
            paused: initial_game.paused,
            game_tick: initial_game.game_tick,
            newest_mundane_id: initial_game.newest_mundane_id,
        });
        true
    }
}
