//! The AI conversation as a state machine.
//!
//! A [`Session`] owns everything that decides what the AI is asked and when:
//! the queue of inputs waiting for the AI, the conversation history, the turn
//! in flight, and whether processing is blocked. The app supplies a [`Context`]
//! describing the outside world and
//! carries out the ordered [`ChatEffect`]s returned by session operations.

use std::{collections::VecDeque, sync::Arc};

use tokio_util::sync::CancellationToken;

use crate::{
    ai::{
        build_prompt_with_notes, history_exceeds_hard_limit_with_notes,
        history_exceeds_snapshot_budget, is_no_comment, should_compact_with_notes,
        trace_compaction_decision, AiInput, CompactionOutput, History, PersistedChatState, Prompt,
        PromptGameState, TicksSinceLastPrompt, TurnError, TurnOutput,
    },
    ai_config::AiConfiguration,
    budget::{BudgetAssessment, BudgetViolation},
    notes::{Note, NoteSource, Notes},
    notifications::{DisplayMessage, DisplayMessageKind, InputState, NotificationId},
    telemetry::CancellationCause,
};

/// How many completed turns are kept as rollback checkpoints.
const MAX_TURN_RECORDS: usize = 50;
/// How many history-growing turns may follow compaction before the soft
/// threshold is considered again. Hard context exhaustion still overrides it.
const COMPACTION_COOLDOWN_TURNS: usize = 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ChatState {
    Idle,
    Processing,
    Blocked,
    Paused,
}

/// The latest game-state observation supplied to prompts.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct GameObservation {
    pub game_tick: Option<u64>,
    pub paused: Option<bool>,
    pub newest_mundane_id: Option<i64>,
}

/// What the session needs to know about the world for a transition.
#[derive(Clone, Debug)]
pub(crate) struct Context {
    /// The active AI configuration, if there is one.
    pub configuration: Result<Option<AiConfiguration>, String>,
    /// Whether urgent announcements and knowledge updates can start a turn.
    pub event_turns: bool,
    /// Whether the AI gets a turn at regular intervals while the game runs.
    pub periodic_turns: bool,
    /// The next fortress-scoped note ID, captured when the transition is handled.
    pub next_note_id: u64,
    /// Whether the global spending safeguard permits starting another turn.
    pub budget: BudgetAssessment,
    pub game: GameObservation,
}

impl Context {
    fn has_configuration(&self) -> bool {
        matches!(self.configuration, Ok(Some(_)))
    }
}

#[derive(Debug)]
pub(crate) enum ChatEffect {
    Notify(DisplayMessage),
    /// Change the state of the inputs up to and including `through`.
    TransitionInputs {
        through: NotificationId,
        from: InputState,
        to: InputState,
    },
    /// Replace the automatic text surrounding a notification's explicit text.
    SetAutomaticText {
        notification_id: NotificationId,
        automatic_prefix: String,
        automatic_suffix: String,
    },
    /// Run a turn. Report its end with [`ChatSession::turn_finished`] and the same
    /// `turn_id`. The turn is cancelled through `cancel`.
    StartTurn {
        turn_id: u64,
        configuration: AiConfiguration,
        history: History,
        prompt: Prompt,
        cancel: CancellationToken,
        notes: Notes,
        announcement_cursors: crate::ai::AnnouncementCursors,
    },
    /// Replace older history with an AI-written summary. Report its end with
    /// [`ChatSession::compaction_finished`] and the same `compaction_id`. Cancelled
    /// through `cancel`.
    StartCompaction {
        compaction_id: u64,
        configuration: AiConfiguration,
        history: History,
        cancel: CancellationToken,
        notes: Notes,
    },
    /// Persist the committed history and notebook as one fortress snapshot.
    PersistChatState(PersistedChatState),
    /// AI processing just became blocked: warn the player, and pause the game.
    Block {
        reason: String,
    },
    /// AI processing was paused before a turn because of a budget violation.
    BudgetViolation(BudgetViolation),
    /// Show the chat state to the player.
    PublishChatState(ChatState),
    /// Show the rollback floor to the player: the id of the oldest
    /// notification still eligible for a rollback, if any.
    PublishRollbackFloor(Option<NotificationId>),
    /// Remove every log entry at or after this id. Irrecoverable.
    TruncateLog(NotificationId),
}

struct InFlight {
    turn_id: u64,
    /// The inputs the turn consumes are the first `prompt.included_inputs` of
    /// the queue; they stay there until the turn succeeds.
    prompt: Prompt,
    cancel: CancellationToken,
    discard_on_cancel: bool,
    discard_check_in_on_failure: bool,
    notes_before: Notes,
}

/// A history-compaction job in flight. At most one of this and [`InFlight`]
/// exists at a time: compaction gates starting a turn, and a turn gates
/// starting compaction.
struct InFlightCompaction {
    compaction_id: u64,
    cancel: CancellationToken,
}

impl InFlight {
    fn request_cancel(&self, cause: CancellationCause) {
        if !self.cancel.is_cancelled() {
            crate::telemetry::emit(
                "cancellation_requested",
                serde_json::json!({"kind": "turn", "turn_id": self.turn_id, "cause": cause}),
            );
        }
        self.cancel.cancel();
    }
}

impl InFlightCompaction {
    fn request_cancel(&self, cause: CancellationCause) {
        if !self.cancel.is_cancelled() {
            crate::telemetry::emit(
                "cancellation_requested",
                serde_json::json!({"kind": "compaction", "compaction_id": self.compaction_id, "cause": cause}),
            );
        }
        self.cancel.cancel();
    }
}

/// A completed turn, retained so its inputs' user text can be recovered if the
/// conversation is rolled back to before it.
struct TurnRecord {
    inputs: Vec<AiInput>,
    history_before: History,
    notes_before: Notes,
    knowledge_before: Option<Arc<crate::knowledge::KnowledgeVersions>>,
    newest_processed_urgent_announcement_id_before: Option<i64>,
    newest_processed_mundane_announcement_id_before: Option<i64>,
}

impl TurnRecord {
    /// Whether this turn included the input with notification id `id`.
    fn contains(&self, id: NotificationId) -> bool {
        self.inputs
            .iter()
            .any(|input| input.notification_id() == Some(id))
    }

    /// The first notification id among this turn's inputs, if any.
    fn first_notification(&self) -> Option<NotificationId> {
        self.inputs.iter().find_map(AiInput::notification_id)
    }
}

/// The session state for a conversation, including the input queue, history,
/// completed turns, and in-flight operations.
///
/// Decides when AI runs, tracks turns for rollback, and manages history
/// compaction. Its operations return ordered effects for the app to perform.
pub(crate) struct ChatSession {
    /// Inputs for the AI, oldest first.
    queue: VecDeque<AiInput>,
    history: History,
    notes: Notes,
    knowledge_versions: Option<Arc<crate::knowledge::KnowledgeVersions>>,
    newest_processed_urgent_announcement_id: Option<i64>,
    newest_processed_mundane_announcement_id: Option<i64>,
    highest_observed_urgent_announcement_id: Option<i64>,
    saved_newest_processed_urgent_announcement_id: Option<i64>,
    saved_newest_processed_mundane_announcement_id: Option<i64>,
    announcement_progress_unpersisted: bool,
    /// Game tick at which the last prompt started, restored from saves when
    /// available.
    last_prompt_game_tick: Option<u64>,
    /// Completed turns, oldest first, for rollback. At most
    /// [`MAX_TURN_RECORDS`].
    records: VecDeque<TurnRecord>,
    /// User-request notifications currently showing automatic text for an
    /// uncommitted prompt. A later prompt clears text from any no longer listed.
    automatic_prompt_targets: Vec<NotificationId>,
    in_flight: Option<InFlight>,
    /// A compaction job in flight, if any.
    in_flight_compaction: Option<InFlightCompaction>,
    /// History-growing turns allowed after compaction before applying the soft
    /// threshold again. Hard exhaustion overrides this.
    compaction_cooldown_turns: usize,
    blocked: bool,
    paused: bool,
    /// Whether the current pause was imposed by the spending safeguard.
    budget_paused: bool,
    /// Whether the next turn should carry the "the conversation was rolled
    /// back" note. Cleared once a turn that included it succeeds.
    rolled_back_note_due: bool,
    next_turn_id: u64,
    next_compaction_id: u64,
    periodic_enabled: bool,
    /// The last chat state sent out in an [`ChatEffect::PublishChatState`].
    published: ChatState,
    /// The last rollback floor sent out in an
    /// [`ChatEffect::PublishRollbackFloor`].
    published_floor: Option<NotificationId>,
}

fn failure_message(error: &str) -> String {
    format!(
        "AI request failed. Your chat and collected reports are retained; AI processing is paused until you resume. {error}"
    )
}

impl ChatSession {
    /// Creates an empty, unpaused session with the default fortress-history note.
    pub fn new() -> Self {
        Self {
            queue: VecDeque::new(),
            history: History::default(),
            notes: Notes::with_fort_history(),
            knowledge_versions: None,
            newest_processed_urgent_announcement_id: None,
            newest_processed_mundane_announcement_id: None,
            highest_observed_urgent_announcement_id: None,
            saved_newest_processed_urgent_announcement_id: None,
            saved_newest_processed_mundane_announcement_id: None,
            announcement_progress_unpersisted: false,
            last_prompt_game_tick: None,
            records: VecDeque::new(),
            automatic_prompt_targets: Vec::new(),
            in_flight: None,
            in_flight_compaction: None,
            compaction_cooldown_turns: 0,
            blocked: false,
            paused: false,
            budget_paused: false,
            rolled_back_note_due: false,
            next_turn_id: 0,
            next_compaction_id: 0,
            periodic_enabled: false,
            published: ChatState::Idle,
            published_floor: None,
        }
    }

    /// Returns the displayed state; pause and blocking take precedence over a
    /// turn or history compaction.
    pub(crate) fn chat_state(&self) -> ChatState {
        if self.paused {
            ChatState::Paused
        } else if self.blocked {
            ChatState::Blocked
        } else if self.in_flight.is_some() || self.in_flight_compaction.is_some() {
            ChatState::Processing
        } else {
            ChatState::Idle
        }
    }

    /// Returns the committed notebook, excluding uncommitted in-flight changes.
    pub(crate) fn notes(&self) -> &Notes {
        &self.notes
    }

    /// Installs the knowledge baseline used to identify and commit changes.
    pub(crate) fn set_knowledge_versions(&mut self, versions: crate::knowledge::KnowledgeVersions) {
        self.knowledge_versions = Some(Arc::new(versions));
    }

    /// Returns a shared snapshot of the committed knowledge baseline, if installed.
    pub(crate) fn shared_knowledge_versions(
        &self,
    ) -> Option<Arc<crate::knowledge::KnowledgeVersions>> {
        self.knowledge_versions.clone()
    }

    /// Restores both the current and last-saved announcement cursors.
    pub(crate) fn restore_announcement_progress(
        &mut self,
        urgent: Option<i64>,
        mundane: Option<i64>,
    ) {
        self.newest_processed_urgent_announcement_id = urgent;
        self.newest_processed_mundane_announcement_id = mundane;
        self.saved_newest_processed_urgent_announcement_id = urgent;
        self.saved_newest_processed_mundane_announcement_id = mundane;
        self.announcement_progress_unpersisted = false;
    }

    /// Installs validated chat state for the current site.
    ///
    /// Returns an error without replacing the state if the required fortress
    /// history note cannot be ensured.
    pub(crate) fn restore_chat_state(
        &mut self,
        history: History,
        mut notes: Notes,
        last_prompt_game_tick: Option<u64>,
    ) -> Result<(), String> {
        notes.ensure_fort_history()?;
        self.history = history;
        self.notes = notes;
        self.last_prompt_game_tick = last_prompt_game_tick;
        self.automatic_prompt_targets.clear();
        Ok(())
    }

    fn persisted_state(&self, next_note_id: u64) -> PersistedChatState {
        PersistedChatState {
            history: self.history.clone(),
            notes: self.notes.clone(),
            next_note_id,
            knowledge_versions: self.knowledge_versions.as_deref().cloned(),
            newest_processed_urgent_announcement_id: self.newest_processed_urgent_announcement_id,
            newest_processed_mundane_announcement_id: self.newest_processed_mundane_announcement_id,
            last_prompt_game_tick: self.last_prompt_game_tick,
        }
    }

    fn prompt_game_state(&self, context: &Context) -> PromptGameState {
        let ticks_since_last_prompt = match context.game.game_tick {
            None => TicksSinceLastPrompt::Unknown,
            Some(current) => match self.last_prompt_game_tick {
                Some(last) => TicksSinceLastPrompt::Ticks(current.saturating_sub(last)),
                None => TicksSinceLastPrompt::NoPreviousPrompt,
            },
        };
        let newest_urgent = self.highest_observed_urgent_announcement_id;
        let unprocessed = |newest: Option<i64>, processed: Option<i64>| {
            newest.is_some_and(|id| processed.is_none_or(|done| id > done))
        };
        PromptGameState {
            ticks_since_last_prompt,
            new_unprocessed_urgent_announcements: unprocessed(
                newest_urgent,
                self.newest_processed_urgent_announcement_id,
            ),
            new_unprocessed_mundane_announcements: unprocessed(
                context.game.newest_mundane_id,
                self.newest_processed_mundane_announcement_id,
            ),
            paused: context.game.paused,
        }
    }

    /// Cancels work and discards state belonging to the previous fortress.
    ///
    /// Preserves pause and periodic-enable settings. Operation IDs remain
    /// monotonic so late results cannot be mistaken for new work. The caller
    /// must reset external notification state separately.
    pub(crate) fn reset_for_fortress(&mut self) {
        if let Some(in_flight) = &self.in_flight {
            in_flight.request_cancel(CancellationCause::FortressChanged);
        }
        if let Some(compaction) = &self.in_flight_compaction {
            compaction.request_cancel(CancellationCause::FortressChanged);
        }
        let paused = self.paused;
        let budget_paused = self.budget_paused;
        let periodic_enabled = self.periodic_enabled;
        let next_turn_id = self.next_turn_id;
        let next_compaction_id = self.next_compaction_id;
        *self = Self::new();
        self.paused = paused;
        self.budget_paused = budget_paused;
        self.periodic_enabled = periodic_enabled;
        self.published = self.chat_state();
        self.next_turn_id = next_turn_id;
        self.next_compaction_id = next_compaction_id;
    }

    /// Counts queued urgent-announcement and knowledge inputs, including in-flight inputs.
    pub(crate) fn pending_report_count(&self) -> usize {
        self.queue
            .iter()
            .filter(|i| {
                matches!(
                    i,
                    AiInput::UrgentAnnouncements { .. } | AiInput::KnowledgeUpdate { .. }
                )
            })
            .count()
    }

    #[cfg(test)]
    /// Returns committed conversation history.
    pub(crate) fn history(&self) -> &History {
        &self.history
    }

    #[cfg(test)]
    /// Returns the first queued check-in's game date, including an in-flight one.
    pub(crate) fn pending_checkin_date(&self) -> Option<&str> {
        self.queue.iter().find_map(|input| match input {
            AiInput::PeriodicCheck { game_date } => Some(game_date.as_str()),
            _ => None,
        })
    }

    #[cfg(test)]
    /// Returns the highest queued urgent-announcement ID, including in-flight inputs.
    pub(crate) fn pending_urgent_announcement_id(&self) -> Option<i64> {
        self.queue
            .iter()
            .filter_map(|input| match input {
                AiInput::UrgentAnnouncements { through_id } => Some(*through_id),
                _ => None,
            })
            .max()
    }

    #[cfg(test)]
    /// Returns the AI's newest processed urgent-announcement cursor.
    pub(crate) fn processed_urgent_announcement_id(&self) -> Option<i64> {
        self.newest_processed_urgent_announcement_id
    }

    #[cfg(test)]
    /// Merges the queued knowledge changes, including in-flight inputs.
    pub(crate) fn pending_knowledge_changes(&self) -> crate::knowledge::KnowledgeChanges {
        let mut changes = crate::knowledge::KnowledgeChanges::default();
        for input in &self.queue {
            if let AiInput::KnowledgeUpdate {
                changes: update, ..
            } = input
            {
                changes.merge(update.clone());
            }
        }
        changes
    }

    /// Whether queued or in-flight inputs include knowledge changes.
    pub(crate) fn has_pending_knowledge_changes(&self) -> bool {
        self.queue
            .iter()
            .any(|input| matches!(input, AiInput::KnowledgeUpdate { .. }))
    }

    /// Counts queued player requests and startup orientations, including in-flight inputs.
    pub(crate) fn pending_request_count(&self) -> usize {
        self.queue.iter().filter(|i| i.is_request()).count()
    }

    /// Copies queued player-request text in order, including in-flight inputs.
    ///
    /// Excludes startup orientation; the app uses this to retain requests across
    /// a same-fortress reload or warn about their loss on a fortress change.
    pub(crate) fn pending_user_requests(&self) -> Vec<String> {
        self.queue
            .iter()
            .filter_map(|input| match input {
                AiInput::UserRequest { text, .. } => Some(text.clone()),
                _ => None,
            })
            .collect()
    }

    fn remove_queued_check_in(&mut self) {
        let in_flight = self
            .in_flight
            .as_ref()
            .map_or(0, |flight| flight.prompt.included_inputs);
        let mut index = 0;
        self.queue.retain(|input| {
            let keep = index < in_flight || !matches!(input, AiInput::PeriodicCheck { .. });
            index += 1;
            keep
        });
    }

    fn remove_check_in_prefix(&mut self, length: usize) {
        let mut index = 0;
        self.queue.retain(|input| {
            let keep = index >= length || !matches!(input, AiInput::PeriodicCheck { .. });
            index += 1;
            keep
        });
    }

    fn coalesce_check_ins(&mut self) {
        let latest = self.queue.iter().rev().find_map(|input| match input {
            AiInput::PeriodicCheck { game_date } => Some(game_date.clone()),
            _ => None,
        });
        if let Some(latest) = latest {
            let mut found = false;
            self.queue.retain_mut(|input| match input {
                AiInput::PeriodicCheck { game_date } if !found => {
                    *game_date = latest.clone();
                    found = true;
                    true
                }
                AiInput::PeriodicCheck { .. } => false,
                _ => true,
            });
        }
    }

    fn queue_periodic_check(&mut self, context: &Context, game_date: String) -> bool {
        if !context.periodic_turns {
            return false;
        }

        let in_flight = self
            .in_flight
            .as_ref()
            .map_or(0, |flight| flight.prompt.included_inputs);
        let pending = self
            .queue
            .iter_mut()
            .skip(in_flight)
            .find_map(|input| match input {
                AiInput::PeriodicCheck { game_date } => Some(game_date),
                _ => None,
            });
        if let Some(pending_date) = pending {
            *pending_date = game_date;
        } else {
            self.queue.push_back(AiInput::PeriodicCheck { game_date });
        }
        self.queue_unprocessed_urgent_announcement();
        true
    }

    fn queue_urgent_announcement(&mut self, id: i64) {
        let in_flight = self
            .in_flight
            .as_ref()
            .map_or(0, |flight| flight.prompt.included_inputs);
        if let Some(through_id) = self.queue.iter_mut().skip(in_flight).find_map(|input| {
            if let AiInput::UrgentAnnouncements { through_id } = input {
                Some(through_id)
            } else {
                None
            }
        }) {
            *through_id = (*through_id).max(id);
        } else {
            self.queue
                .push_back(AiInput::UrgentAnnouncements { through_id: id });
        }
    }

    fn queue_unprocessed_urgent_announcement(&mut self) {
        if let Some(id) = self.highest_observed_urgent_announcement_id {
            if self
                .newest_processed_urgent_announcement_id
                .is_none_or(|done| id > done)
            {
                self.queue_urgent_announcement(id);
            }
        }
    }

    fn observe_urgent_announcement(&mut self, id: i64) -> bool {
        if self
            .newest_processed_urgent_announcement_id
            .is_some_and(|done| id <= done)
        {
            return false;
        }
        let previous = self.highest_observed_urgent_announcement_id;
        self.highest_observed_urgent_announcement_id = Some(previous.map_or(id, |old| old.max(id)));
        if previous.is_none_or(|old| id > old)
            || !self
                .queue
                .iter()
                .any(|input| matches!(input, AiInput::UrgentAnnouncements { .. }))
        {
            self.queue_urgent_announcement(previous.map_or(id, |old| old.max(id)));
        }
        true
    }

    fn queued_turn_ready(&self, context: &Context) -> bool {
        self.queue.iter().any(|input| {
            context.event_turns
                || !matches!(
                    input,
                    AiInput::UrgentAnnouncements { .. } | AiInput::KnowledgeUpdate { .. }
                )
        })
    }

    /// The id of the oldest notification still eligible for a rollback: the
    /// first notification covered by a retained checkpoint, or, if no
    /// completed turn has a notification yet, the first still-queued input.
    /// `None` when there is nothing eligible to roll back to.
    pub(crate) fn rollback_floor(&self) -> Option<NotificationId> {
        self.records
            .iter()
            .find_map(TurnRecord::first_notification)
            .or_else(|| self.queue.iter().find_map(AiInput::notification_id))
    }

    /// Queues a player request and already-validated game signals as one batch.
    ///
    /// Signals are recorded before attempting to start the player's turn, so
    /// they cannot independently trigger an earlier automatic turn.
    pub(crate) fn handle_player_with_signals(
        &mut self,
        context: &Context,
        text: String,
        id: NotificationId,
        urgent_id: Option<i64>,
        checkin_date: Option<String>,
    ) -> Vec<ChatEffect> {
        if let Some(urgent_id) = urgent_id {
            self.observe_urgent_announcement(urgent_id);
        }
        if let Some(checkin_date) = checkin_date {
            self.queue_periodic_check(context, checkin_date);
        }
        self.user_request(context, text, Some(id))
    }

    fn finish_effects(&mut self, mut effects: Vec<ChatEffect>) -> Vec<ChatEffect> {
        let state = self.chat_state();
        if state != self.published {
            self.published = state;
            effects.push(ChatEffect::PublishChatState(state));
        }
        let floor = self.rollback_floor();
        if floor != self.published_floor {
            self.published_floor = floor;
            effects.push(ChatEffect::PublishRollbackFloor(floor));
        }
        effects
    }

    /// Applies a transition and appends any changed published state.
    fn transition(
        &mut self,
        event: &'static str,
        apply: impl FnOnce(&mut Self, &mut Vec<ChatEffect>),
    ) -> Vec<ChatEffect> {
        let mut effects = Vec::new();
        tracing::trace_span!("step", event).in_scope(|| apply(self, &mut effects));
        self.finish_effects(effects)
    }

    fn queue_request(
        &mut self,
        context: &Context,
        input: AiInput,
        event: &'static str,
    ) -> Vec<ChatEffect> {
        self.transition(event, |session, effects| {
            tracing::trace!(
                user_request_id = ?input.notification_id(),
                "Handling user request"
            );
            session.queue.push_back(input);
            session.queue_unprocessed_urgent_announcement();
            session.try_start_turn(context, effects, "player message or orientation");
        })
    }

    /// Queues a player request and tries to start a turn.
    ///
    /// `id` identifies its pending display notification, if one exists.
    pub(crate) fn user_request(
        &mut self,
        context: &Context,
        text: String,
        id: Option<NotificationId>,
    ) -> Vec<ChatEffect> {
        self.queue_request(context, AiInput::UserRequest { text, id }, "UserRequest")
    }

    /// Queues a hidden orientation request and tries to start a turn.
    ///
    /// Orientation prompts never accumulate: a request is ignored while
    /// another orientation is queued or in flight.
    pub(crate) fn startup_orientation(
        &mut self,
        context: &Context,
        text: String,
    ) -> Vec<ChatEffect> {
        if self
            .queue
            .iter()
            .any(|input| matches!(input, AiInput::StartupOrientation { .. }))
        {
            tracing::debug!("Ignoring orientation request; another orientation is already pending");
            return self.transition("StartupOrientationIgnored", |_, _| {});
        }
        self.queue_request(
            context,
            AiInput::StartupOrientation { text },
            "StartupOrientation",
        )
    }

    /// Records an urgent announcement and starts a turn if automatic turns permit.
    ///
    /// `id` is an observed announcement ID, not notification text; pending
    /// signals are coalesced to the highest observed ID.
    pub(crate) fn urgent_announcement(&mut self, context: &Context, id: i64) -> Vec<ChatEffect> {
        self.transition("UrgentAnnouncement", |session, effects| {
            if session.observe_urgent_announcement(id)
                && context.event_turns
                && context.has_configuration()
            {
                session.try_start_turn(context, effects, "urgent announcement");
            }
        })
    }

    /// Queues a knowledge change and starts a turn if automatic turns permit.
    ///
    /// `id` identifies its pending display notification, if one exists.
    pub(crate) fn knowledge_update(
        &mut self,
        context: &Context,
        changes: crate::knowledge::KnowledgeChanges,
        id: Option<NotificationId>,
    ) -> Vec<ChatEffect> {
        self.transition("KnowledgeUpdate", |session, effects| {
            session
                .queue
                .push_back(AiInput::KnowledgeUpdate { changes, id });
            if context.event_turns && context.has_configuration() {
                session.try_start_turn(context, effects, "knowledge update");
            }
        })
    }

    /// Updates durable announcement cursors after a save in the current fortress.
    ///
    /// On failure, restores the saved cursors only if this snapshot still
    /// matches the current history and cursors. The caller must reject results
    /// from obsolete fortress sessions before invoking this method.
    pub(crate) fn chat_state_saved(
        &mut self,
        state: PersistedChatState,
        success: bool,
    ) -> Vec<ChatEffect> {
        self.transition("ChatStateSaved", |session, _effects| {
            let save_is_current = state.history == session.history
                && state.newest_processed_urgent_announcement_id
                    == session.newest_processed_urgent_announcement_id
                && state.newest_processed_mundane_announcement_id
                    == session.newest_processed_mundane_announcement_id;
            if success {
                session.saved_newest_processed_urgent_announcement_id =
                    state.newest_processed_urgent_announcement_id;
                session.saved_newest_processed_mundane_announcement_id =
                    state.newest_processed_mundane_announcement_id;
                session.announcement_progress_unpersisted = session
                    .newest_processed_urgent_announcement_id
                    != session.saved_newest_processed_urgent_announcement_id
                    || session.newest_processed_mundane_announcement_id
                        != session.saved_newest_processed_mundane_announcement_id;
            } else if save_is_current && session.announcement_progress_unpersisted {
                session.newest_processed_urgent_announcement_id =
                    session.saved_newest_processed_urgent_announcement_id;
                session.newest_processed_mundane_announcement_id =
                    session.saved_newest_processed_mundane_announcement_id;
                session.announcement_progress_unpersisted = false;
            }
        })
    }

    /// Coalesces a due check-in and tries to start a turn when enabled.
    ///
    /// The caller must validate the fortress and check-in settings revision.
    pub(crate) fn periodic_check_due(
        &mut self,
        context: &Context,
        game_date: String,
    ) -> Vec<ChatEffect> {
        self.transition("PeriodicCheckDue", |session, effects| {
            if session.queue_periodic_check(context, game_date) && context.has_configuration() {
                session.try_start_turn(context, effects, "periodic check-in");
            }
        })
    }

    /// Applies current automatic-turn settings and starts newly eligible work.
    ///
    /// Disabling periodic turns removes queued check-ins and marks an in-flight
    /// check-in for removal if its turn fails or is cancelled.
    pub(crate) fn automatic_turns_changed(&mut self, context: &Context) -> Vec<ChatEffect> {
        self.transition("AutomaticTurnsChanged", |session, effects| {
            if session.periodic_enabled != context.periodic_turns {
                session.periodic_enabled = context.periodic_turns;
                if !session.periodic_enabled {
                    session.remove_queued_check_in();
                    if let Some(flight) = &mut session.in_flight {
                        flight.discard_check_in_on_failure = true;
                    }
                }
            }
            if context.event_turns
                && context.has_configuration()
                && session.queue.iter().any(|input| {
                    matches!(
                        input,
                        AiInput::UrgentAnnouncements { .. } | AiInput::KnowledgeUpdate { .. }
                    )
                })
            {
                session.try_start_turn(context, effects, "automatic-turn settings changed");
            }
        })
    }

    /// Applies a turn result if its ID still identifies the in-flight turn.
    ///
    /// A cancelled token overrides even a successful result. Accepted work may
    /// produce effects to publish, persist, block, or start the next turn.
    pub(crate) fn turn_finished(
        &mut self,
        context: &Context,
        turn_id: u64,
        result: Result<TurnOutput, TurnError>,
    ) -> Vec<ChatEffect> {
        self.transition("TurnFinished", |session, effects| {
            tracing::trace!(
                turn_id,
                successful = result.is_ok(),
                "Handling turn finished event"
            );
            session.finish_turn(context, turn_id, result, effects)
        })
    }

    /// Applies a compaction result if its ID still identifies the in-flight job.
    ///
    /// A successful result can persist the compacted history and start queued
    /// work; a failed result blocks processing.
    pub(crate) fn compaction_finished(
        &mut self,
        context: &Context,
        compaction_id: u64,
        result: Result<CompactionOutput, TurnError>,
    ) -> Vec<ChatEffect> {
        self.transition("CompactionFinished", |session, effects| {
            tracing::trace!(compaction_id, "Handling compaction finished event");
            session.finish_compaction(context, compaction_id, result, effects)
        })
    }

    /// Discards hidden queued work and cancels an entirely unnotified turn.
    ///
    /// Removes queued check-ins and requests without notification IDs, but
    /// leaves queued urgent announcements and knowledge updates alone. If all
    /// inputs in the in-flight turn have no notification ID, requests its
    /// cancellation and discards that whole input batch on completion.
    /// Otherwise the in-flight turn is left alone, including any hidden inputs.
    pub(crate) fn discard_unnotified_work(&mut self) -> Vec<ChatEffect> {
        self.transition("CancelUnnotifiedTurn", |session, _effects| {
            let in_flight_inputs = session
                .in_flight
                .as_ref()
                .map_or(0, |in_flight| in_flight.prompt.included_inputs);
            let mut index = 0;
            session.queue.retain(|input| {
                let keep = index < in_flight_inputs
                    || !(matches!(input, AiInput::PeriodicCheck { .. })
                        || input.is_request() && input.notification_id().is_none());
                index += 1;
                keep
            });
            if let Some(in_flight) = &mut session.in_flight {
                let all_unnotified = session
                    .queue
                    .iter()
                    .take(in_flight.prompt.included_inputs)
                    .all(|input| input.notification_id().is_none());
                if all_unnotified {
                    in_flight.discard_on_cancel = true;
                    in_flight.request_cancel(CancellationCause::HiddenInputRemoved);
                }
            }
        })
    }

    /// Pauses or resumes AI work without generally discarding pending inputs.
    ///
    /// Pausing cancels in-flight work and returns its inputs to pending, except
    /// a check-in marked for removal after periodic turns were disabled.
    /// Unpausing attempts to start queued work unless processing is blocked.
    pub(crate) fn set_paused(&mut self, context: &Context, paused: bool) -> Vec<ChatEffect> {
        self.transition("SetPaused", |session, effects| {
            if session.paused == paused {
                return;
            }
            session.paused = paused;
            session.budget_paused = false;
            if paused {
                if let Some(in_flight) = session.in_flight.take() {
                    in_flight.request_cancel(CancellationCause::Paused);
                    if let Some(through) = in_flight.prompt.through {
                        effects.push(ChatEffect::TransitionInputs {
                            through,
                            from: InputState::Processing,
                            to: InputState::Pending,
                        });
                    }
                    if in_flight.discard_check_in_on_failure {
                        session.remove_check_in_prefix(in_flight.prompt.included_inputs);
                    }
                    session.coalesce_check_ins();
                }
                if let Some(compaction) = session.in_flight_compaction.take() {
                    compaction.request_cancel(CancellationCause::Paused);
                }
            } else if !session.budget_allows_processing(context, effects) {
                // Stay paused at the budget gate.
            } else if !session.queue.is_empty() && !matches!(context.configuration, Ok(None)) {
                session.try_start_turn(context, effects, "Companion resumed");
            }
        })
    }

    /// Pauses idle processing when a budget or pricing violation exists.
    ///
    /// A running turn is never interrupted; its completion re-evaluates the
    /// next admission. Already-paused or blocked sessions are left alone.
    pub(crate) fn enforce_budget(&mut self, context: &Context) -> Vec<ChatEffect> {
        self.transition("EnforceBudget", |session, effects| {
            if session.paused
                || session.blocked
                || session.in_flight.is_some()
                || session.in_flight_compaction.is_some()
            {
                return;
            }
            if matches!(context.configuration, Ok(Some(_))) {
                session.budget_allows_processing(context, effects);
            }
        })
    }

    pub(crate) fn is_budget_paused(&self) -> bool {
        self.paused && self.budget_paused
    }

    /// Whether the session could pause now without interrupting active work.
    pub(crate) fn can_enforce_budget(&self) -> bool {
        !self.paused
            && !self.blocked
            && self.in_flight.is_none()
            && self.in_flight_compaction.is_none()
    }

    /// Checks the spending safeguard before admitting a turn. Returns false and
    /// leaves the session paused with the queue intact on violation.
    fn budget_allows_processing(
        &mut self,
        context: &Context,
        effects: &mut Vec<ChatEffect>,
    ) -> bool {
        let BudgetAssessment::Violation(violation) = &context.budget else {
            return true;
        };
        self.paused = true;
        self.budget_paused = true;
        effects.push(ChatEffect::BudgetViolation(violation.clone()));
        false
    }

    /// Clears the blocked state without starting queued work.
    pub(crate) fn resume(&mut self) -> Vec<ChatEffect> {
        self.transition("Resume", |session, _effects| {
            session.blocked = false;
        })
    }

    /// Adds a player note and requests persistence, or notifies of rejection.
    ///
    /// `context.next_note_id` must already include the allocated note ID.
    pub(crate) fn remember_note(
        &mut self,
        context: &Context,
        id: String,
        text: String,
    ) -> Vec<ChatEffect> {
        self.transition("RememberNote", |session, effects| {
            tracing::debug!(note_id = %id, note_bytes = text.len(), "Processing player note creation");
            let result = Note::new(id.clone(), text, NoteSource::Player)
                .and_then(|note| session.notes.add(note));
            match result {
                Ok(()) => {
                    let invalid_high_water_mark = session
                        .notes
                        .next_id_floor()
                        .map_or(true, |minimum| context.next_note_id < minimum);
                    let snapshot_too_large = session
                        .persisted_state(context.next_note_id)
                        .exceeds_snapshot_limit();
                    if invalid_high_water_mark || snapshot_too_large {
                        session.notes.remove(&id);
                        effects.push(ChatEffect::Notify(DisplayMessage::new(
                            DisplayMessageKind::Warning,
                            if invalid_high_water_mark {
                                "The note was not saved because its ID exceeds the persisted high-water mark."
                            } else {
                                "The note was not saved because the combined chat snapshot would exceed its size limit."
                            },
                        )));
                    } else {
                        tracing::debug!(
                            note_id = %id,
                            note_count = session.notes.iter().count(),
                            next_note_id = context.next_note_id,
                            "Player note committed in memory; requesting persistence"
                        );
                        effects.push(ChatEffect::Notify(DisplayMessage::new(
                            DisplayMessageKind::Status,
                            format!("Saved note {id}."),
                        )));
                        effects.push(ChatEffect::PersistChatState(
                            session.persisted_state(context.next_note_id),
                        ));
                    }
                }
                Err(error) => {
                    tracing::debug!(note_id = %id, "Player note creation rejected");
                    effects.push(ChatEffect::Notify(DisplayMessage::new(
                        DisplayMessageKind::Warning,
                        format!("Note was not saved. {error}"),
                    )));
                }
            }
        })
    }

    /// Removes a note and requests persistence, or reports that it was missing.
    ///
    /// The reserved fortress-history note is emptied instead of removed.
    pub(crate) fn forget_note(&mut self, context: &Context, id: String) -> Vec<ChatEffect> {
        self.transition("ForgetNote", |session, effects| {
            if session.notes.forget(&id).is_some() {
                tracing::debug!(
                    note_id = %id,
                    note_count = session.notes.iter().count(),
                    "Player note removed in memory; requesting persistence"
                );
                effects.push(ChatEffect::Notify(DisplayMessage::new(
                    DisplayMessageKind::Status,
                    if id == crate::notes::FORT_HISTORY_ID {
                        format!("Emptied note {id}.")
                    } else {
                        format!("Forgot note {id}.")
                    },
                )));
                effects.push(ChatEffect::PersistChatState(
                    session.persisted_state(context.next_note_id),
                ));
            } else {
                tracing::debug!(note_id = %id, "Player requested removal of a missing note");
                effects.push(ChatEffect::Notify(DisplayMessage::new(
                    DisplayMessageKind::Warning,
                    format!("Note {id} was not found."),
                )));
            }
        })
    }
}

impl ChatSession {
    /// Stops processing until the player resumes it, and says why.
    fn block(&mut self, reason: String, effects: &mut Vec<ChatEffect>) {
        if !self.blocked {
            self.blocked = true;
            effects.push(ChatEffect::Block { reason });
        }
    }

    /// Starts a turn if nothing prevents it: processing is not blocked, no turn
    /// is in flight, and there is something to send.
    fn try_start_turn(
        &mut self,
        context: &Context,
        effects: &mut Vec<ChatEffect>,
        trigger: &'static str,
    ) {
        if self.paused
            || self.blocked
            || self.in_flight.is_some()
            || self.in_flight_compaction.is_some()
        {
            if tracing::enabled!(tracing::Level::DEBUG) && self.pending_report_count() > 0 {
                let reason = if self.paused {
                    "Companion is paused"
                } else if self.blocked {
                    "Companion is blocked"
                } else if self.in_flight.is_some() {
                    "an AI turn is in progress"
                } else {
                    "history compaction is in progress"
                };
                tracing::debug!(
                    trigger,
                    pending_reports = self.pending_report_count(),
                    paused = self.paused,
                    blocked = self.blocked,
                    turn_in_flight = self.in_flight.is_some(),
                    compaction_in_flight = self.in_flight_compaction.is_some(),
                    "AI turn deferred after {trigger}: {reason}"
                );
            }
            return;
        }
        if !self.budget_allows_processing(context, effects) {
            return;
        }
        let configuration = match &context.configuration {
            Ok(Some(configuration)) => configuration.clone(),
            Ok(None) => {
                self.block("No active AI configuration.".to_owned(), effects);
                return;
            }
            Err(error) => {
                self.block(failure_message(error), effects);
                return;
            }
        };
        let state_exceeds_snapshot_limit = self
            .persisted_state(context.next_note_id)
            .exceeds_snapshot_limit();
        let compact = should_compact_with_notes(&self.history, &configuration, &self.notes)
            || state_exceeds_snapshot_limit;
        let hard_limit_reached =
            history_exceeds_hard_limit_with_notes(&self.history, &configuration, &self.notes);
        if compact && (self.compaction_cooldown_turns == 0 || hard_limit_reached) {
            tracing::debug!(
                queued_player_messages = self.pending_request_count(),
                queued_reports = self.pending_report_count(),
                queued_hidden_inputs = self
                    .queue
                    .iter()
                    .filter(|input| input.notification_id().is_none())
                    .count(),
                "Compaction is gating the next AI turn"
            );
            trace_compaction_decision(
                &self.history,
                &configuration,
                &self.notes,
                state_exceeds_snapshot_limit,
                self.compaction_cooldown_turns,
                self.queue.len(),
            );
            self.start_compaction(configuration, effects);
            return;
        }
        let game_state = self.prompt_game_state(context);
        let Some(prompt) = build_prompt_with_notes(
            &self.history,
            &self.queue,
            &configuration,
            self.rolled_back_note_due,
            &game_state,
            &self.notes,
        ) else {
            return;
        };
        if let Some(tick) = context.game.game_tick {
            self.last_prompt_game_tick = Some(tick);
        }
        let turn_id = self.next_turn_id;
        self.next_turn_id += 1;
        let attached_to_request = self.attach_automatic_text(&prompt, effects);
        if !attached_to_request && prompt.explicit_text().is_empty() {
            effects.push(ChatEffect::Notify(DisplayMessage::automatic_prompt(
                prompt.content().to_owned(),
            )));
        }
        if let Some(through) = prompt.through {
            effects.push(ChatEffect::TransitionInputs {
                through,
                from: InputState::Pending,
                to: InputState::Processing,
            });
        }
        let cancel = CancellationToken::new();
        self.in_flight = Some(InFlight {
            turn_id,
            prompt: prompt.clone(),
            cancel: cancel.clone(),
            discard_on_cancel: false,
            discard_check_in_on_failure: false,
            notes_before: self.notes.clone(),
        });
        effects.push(ChatEffect::StartTurn {
            turn_id,
            configuration,
            history: self.history.clone(),
            prompt,
            cancel,
            notes: self.notes.clone(),
            announcement_cursors: crate::ai::AnnouncementCursors {
                urgent: self.newest_processed_urgent_announcement_id,
                mundane: self.newest_processed_mundane_announcement_id,
            },
        });
    }

    /// Attaches the prompt's automatic prefix and suffix to the user-request
    /// notifications that frame it: the prefix on the first included user
    /// request and the suffix on the last. Clears automatic text from
    /// previously targeted requests that this prompt no longer includes.
    /// Returns whether any user-request notification was targeted.
    fn attach_automatic_text(&mut self, prompt: &Prompt, effects: &mut Vec<ChatEffect>) -> bool {
        let user_ids: Vec<NotificationId> = self
            .queue
            .iter()
            .take(prompt.included_inputs)
            .filter_map(|input| match input {
                AiInput::UserRequest { id: Some(id), .. } => Some(*id),
                _ => None,
            })
            .collect();
        let mut targets = Vec::new();
        if let (Some(first), Some(last)) = (user_ids.first().copied(), user_ids.last().copied()) {
            if first == last {
                targets.push((
                    first,
                    prompt.automatic_prefix().to_owned(),
                    prompt.automatic_suffix().to_owned(),
                ));
            } else {
                targets.push((first, prompt.automatic_prefix().to_owned(), String::new()));
                targets.push((last, String::new(), prompt.automatic_suffix().to_owned()));
            }
        }
        let new_ids: Vec<NotificationId> = targets.iter().map(|(id, _, _)| *id).collect();
        for old in &self.automatic_prompt_targets {
            if !new_ids.contains(old) {
                effects.push(ChatEffect::SetAutomaticText {
                    notification_id: *old,
                    automatic_prefix: String::new(),
                    automatic_suffix: String::new(),
                });
            }
        }
        for (notification_id, automatic_prefix, automatic_suffix) in targets {
            effects.push(ChatEffect::SetAutomaticText {
                notification_id,
                automatic_prefix,
                automatic_suffix,
            });
        }
        let targeted = !new_ids.is_empty();
        self.automatic_prompt_targets = new_ids;
        targeted
    }

    /// Starts a compaction job that reports back with
    /// [`Self::compaction_finished`].
    fn start_compaction(&mut self, configuration: AiConfiguration, effects: &mut Vec<ChatEffect>) {
        let compaction_id = self.next_compaction_id;
        self.next_compaction_id += 1;
        let cancel = CancellationToken::new();
        self.in_flight_compaction = Some(InFlightCompaction {
            compaction_id,
            cancel: cancel.clone(),
        });
        tracing::debug!(compaction_id, "Dispatching history compaction");
        effects.push(ChatEffect::StartCompaction {
            compaction_id,
            configuration,
            history: self.history.clone(),
            cancel,
            notes: self.notes.clone(),
        });
    }

    fn finish_turn(
        &mut self,
        context: &Context,
        turn_id: u64,
        result: Result<TurnOutput, TurnError>,
        effects: &mut Vec<ChatEffect>,
    ) {
        let Some(InFlight {
            prompt,
            discard_on_cancel,
            discard_check_in_on_failure,
            notes_before,
            cancel,
            ..
        }) = self.in_flight.take_if(|f| f.turn_id == turn_id)
        else {
            crate::telemetry::emit(
                "turn_discarded",
                serde_json::json!({"turn_id": turn_id, "reason": "stale"}),
            );
            return; // Not the turn in flight: a stale report.
        };
        let finish_inputs = |to: InputState| {
            prompt.through.map(|through| ChatEffect::TransitionInputs {
                through,
                from: InputState::Processing,
                to,
            })
        };
        let result = if cancel.is_cancelled() {
            Err(TurnError::Cancelled)
        } else {
            result
        };
        match result {
            Ok(TurnOutput {
                history,
                answer,
                exploration_limited,
                notes,
                announcement_progress,
            }) => {
                let notes_changed = notes.as_ref().is_some_and(|notes| notes.has_changes());
                let knowledge_before = self.knowledge_versions.clone();
                let mut knowledge_versions = knowledge_before.clone();
                let mut knowledge_changed = false;
                let mut newest_processed_urgent = self.newest_processed_urgent_announcement_id;
                let mut newest_processed_mundane = self.newest_processed_mundane_announcement_id;
                let mut announcement_progress_changed = false;
                for progress in announcement_progress {
                    let current = if progress.urgent {
                        newest_processed_urgent
                    } else {
                        newest_processed_mundane
                    };
                    if !progress.can_advance_cursor(current) {
                        continue;
                    }
                    if let Some(highest) = progress.highest_id {
                        let updated = match current {
                            Some(current) => highest > current,
                            None => true,
                        };
                        if updated {
                            if progress.urgent {
                                newest_processed_urgent = Some(highest);
                            } else {
                                newest_processed_mundane = Some(highest);
                            }
                            announcement_progress_changed = true;
                        }
                    }
                }
                self.announcement_progress_unpersisted |= announcement_progress_changed;
                for input in self.queue.iter().take(prompt.included_inputs) {
                    if let (AiInput::KnowledgeUpdate { changes, .. }, Some(versions)) =
                        (input, &mut knowledge_versions)
                    {
                        changes.apply_to(Arc::make_mut(versions));
                        knowledge_changed = true;
                    }
                }
                let mut committed_notes = self.notes.clone();
                if let Some(workspace) = notes.filter(|notes| notes.has_changes()) {
                    let merged = match workspace.commit(&self.notes) {
                        Ok(merged) => merged,
                        Err(error) => {
                            crate::telemetry::emit(
                                "turn_rejected",
                                serde_json::json!({"reason": "note_commit"}),
                            );
                            effects.extend(finish_inputs(InputState::Pending));
                            if discard_check_in_on_failure {
                                self.remove_check_in_prefix(prompt.included_inputs);
                            }
                            self.coalesce_check_ins();
                            self.block(
                                failure_message(&format!("Note commit failed: {error}")),
                                effects,
                            );
                            return;
                        }
                    };
                    committed_notes = merged;
                }
                if notes_changed || knowledge_changed {
                    let candidate = PersistedChatState {
                        history: history.clone(),
                        notes: committed_notes.clone(),
                        next_note_id: context.next_note_id,
                        knowledge_versions: knowledge_versions.as_deref().cloned(),
                        newest_processed_urgent_announcement_id: newest_processed_urgent,
                        newest_processed_mundane_announcement_id: newest_processed_mundane,
                        last_prompt_game_tick: self.last_prompt_game_tick,
                    };
                    if candidate.exceeds_snapshot_limit() {
                        crate::telemetry::emit(
                            "turn_rejected",
                            serde_json::json!({"reason": "snapshot_limit"}),
                        );
                        effects.extend(finish_inputs(InputState::Pending));
                        if discard_check_in_on_failure {
                            self.remove_check_in_prefix(prompt.included_inputs);
                        }
                        self.coalesce_check_ins();
                        self.block("The turn could not be committed because the combined snapshot exceeds its size limit.".to_owned(), effects);
                        return;
                    }
                }
                self.notes = committed_notes;
                self.knowledge_versions = knowledge_versions;
                self.automatic_prompt_targets.clear();
                let is_user_interaction = prompt.kind.is_user_interaction();
                let inputs = self.queue.drain(..prompt.included_inputs).collect();
                let history_changed = history != self.history;
                let history_before = std::mem::replace(&mut self.history, history);
                if history_changed && self.compaction_cooldown_turns > 0 {
                    self.compaction_cooldown_turns -= 1;
                }
                self.records.push_back(TurnRecord {
                    inputs,
                    history_before,
                    notes_before,
                    knowledge_before,
                    newest_processed_urgent_announcement_id_before: self
                        .newest_processed_urgent_announcement_id,
                    newest_processed_mundane_announcement_id_before: self
                        .newest_processed_mundane_announcement_id,
                });
                self.newest_processed_urgent_announcement_id = newest_processed_urgent;
                self.newest_processed_mundane_announcement_id = newest_processed_mundane;
                if let Some(done) = newest_processed_urgent {
                    self.queue.retain(|input| {
                        !matches!(input, AiInput::UrgentAnnouncements { through_id } if *through_id <= done)
                    });
                }
                while self.records.len() > MAX_TURN_RECORDS {
                    self.records.pop_front();
                }
                if prompt.included_rollback_note {
                    self.rolled_back_note_due = false;
                }
                if exploration_limited {
                    effects.push(ChatEffect::Notify(DisplayMessage::new(
                        DisplayMessageKind::Warning,
                        "The Companion reached a tool or input budget. Its answer may be incomplete; ask it to continue if needed.",
                    )));
                }
                let answer_suppressed = !is_user_interaction && is_no_comment(&answer);
                if !answer_suppressed {
                    effects.push(ChatEffect::Notify(
                        DisplayMessage::new(DisplayMessageKind::Companion, answer)
                            .with_beep(!is_user_interaction),
                    ));
                }
                tracing::info!(
                    turn_id,
                    history_messages = self.history.len(),
                    notes_changed,
                    user_interaction = is_user_interaction,
                    "AI companion turn completed"
                );
                crate::telemetry::emit(
                    "turn_committed",
                    serde_json::json!({
                        "turn_id": turn_id, "notes_changed": notes_changed,
                        "turn_source": prompt.kind.telemetry_source(),
                        "answer_suppressed": answer_suppressed,
                        "exploration_limited": exploration_limited,
                        "history_messages": self.history.len(),
                        "pending_inputs": self.queue.len(),
                    }),
                );
                effects.extend(finish_inputs(InputState::Done));
                let mut state = self.persisted_state(context.next_note_id);
                state.newest_processed_urgent_announcement_id = newest_processed_urgent;
                state.newest_processed_mundane_announcement_id = newest_processed_mundane;
                let should_persist = is_user_interaction
                    || notes_changed
                    || knowledge_changed
                    || announcement_progress_changed;
                let snapshot_too_large = state.exceeds_snapshot_limit();
                if should_persist && !snapshot_too_large {
                    effects.push(ChatEffect::PersistChatState(state));
                } else if snapshot_too_large && is_user_interaction {
                    effects.push(ChatEffect::Notify(DisplayMessage::new(
                        DisplayMessageKind::Warning,
                        "The chat state was not saved because the combined snapshot exceeds its size limit.",
                    )));
                }
                if self.queued_turn_ready(context)
                    || history_exceeds_snapshot_budget(&self.history)
                    || self
                        .persisted_state(context.next_note_id)
                        .exceeds_snapshot_limit()
                {
                    self.try_start_turn(context, effects, "previous turn completed");
                }
            }
            Err(TurnError::Failed(error)) => {
                crate::telemetry::emit(
                    "turn_rejected",
                    serde_json::json!({"turn_id": turn_id, "reason": "runtime_failure", "pending_inputs": self.queue.len()}),
                );
                tracing::error!(turn_id, error = %error, "AI turn failed");
                effects.extend(finish_inputs(InputState::Pending));
                if discard_check_in_on_failure {
                    self.remove_check_in_prefix(prompt.included_inputs);
                }
                self.coalesce_check_ins();
                self.block(failure_message(&error), effects);
            }
            Err(TurnError::Cancelled) => {
                crate::telemetry::emit(
                    "turn_discarded",
                    serde_json::json!({"turn_id": turn_id, "reason": "cancelled", "discard_inputs": discard_on_cancel}),
                );
                if discard_on_cancel {
                    self.queue.drain(..prompt.included_inputs);
                } else {
                    effects.extend(finish_inputs(InputState::Pending));
                    if discard_check_in_on_failure {
                        self.remove_check_in_prefix(prompt.included_inputs);
                    }
                    self.coalesce_check_ins();
                }
            }
        }
    }

    /// Applies the result of a compaction. A stale result, whose id no longer
    /// matches the job in flight (for example after a rollback), is ignored.
    fn finish_compaction(
        &mut self,
        context: &Context,
        compaction_id: u64,
        result: Result<CompactionOutput, TurnError>,
        effects: &mut Vec<ChatEffect>,
    ) {
        let Some(InFlightCompaction { .. }) = self
            .in_flight_compaction
            .take_if(|c| c.compaction_id == compaction_id)
        else {
            crate::telemetry::emit(
                "compaction_discarded",
                serde_json::json!({"compaction_id": compaction_id, "reason": "stale"}),
            );
            tracing::debug!(compaction_id, "Ignoring stale history compaction result");
            return;
        };
        match result {
            Ok(output) => {
                tracing::info!(
                    compaction_id,
                    history_messages = output.history.len(),
                    summary_bytes = output.history.summary().len(),
                    "History compaction completed"
                );
                self.history = output.history;
                self.compaction_cooldown_turns = COMPACTION_COOLDOWN_TURNS;
                effects.push(ChatEffect::Notify(DisplayMessage::new(
                    DisplayMessageKind::Status,
                    "Conversation history was compacted to stay within the AI context budget.",
                )));
                let state = self.persisted_state(context.next_note_id);
                if state.exceeds_snapshot_limit() {
                    crate::telemetry::emit(
                        "compaction_rejected",
                        serde_json::json!({
                            "compaction_id": compaction_id, "reason": "snapshot_limit",
                        }),
                    );
                    self.block(
                        "Chat history and notes still exceed the saved snapshot size limit after compaction."
                            .to_owned(),
                        effects,
                    );
                    return;
                }
                if let Ok(Some(configuration)) = &context.configuration {
                    if history_exceeds_hard_limit_with_notes(
                        &self.history,
                        configuration,
                        &self.notes,
                    ) {
                        crate::telemetry::emit(
                            "compaction_rejected",
                            serde_json::json!({
                                "compaction_id": compaction_id, "reason": "input_limit",
                            }),
                        );
                        self.block(
                            "Chat history and notes still exceed the AI input budget after compaction.".to_owned(),
                            effects,
                        );
                        return;
                    }
                }
                crate::telemetry::emit(
                    "compaction_applied",
                    serde_json::json!({"compaction_id": compaction_id}),
                );
                effects.push(ChatEffect::PersistChatState(state));
                if self.queued_turn_ready(context) {
                    self.try_start_turn(context, effects, "history compaction completed");
                }
            }
            Err(TurnError::Failed(error)) => {
                crate::telemetry::emit(
                    "compaction_rejected",
                    serde_json::json!({"compaction_id": compaction_id}),
                );
                tracing::error!(compaction_id, error = %error, "History compaction failed");
                self.block(format!("AI history compaction failed. {error}"), effects);
            }
            Err(TurnError::Cancelled) => {
                crate::telemetry::emit(
                    "compaction_discarded",
                    serde_json::json!({"compaction_id": compaction_id, "reason": "cancelled"}),
                );
                tracing::debug!(compaction_id, "History compaction cancelled");
            }
        }
    }

    /// Rolls back from a notification and returns recovered player text.
    ///
    /// Combines recovered text with `editor_text` and returns effects to
    /// truncate the log and persist the restored state. Returns an error for an
    /// ineligible target; an in-flight compaction is cancelled even then.
    pub(crate) fn rollback(
        &mut self,
        context: &Context,
        target: NotificationId,
        editor_text: String,
    ) -> (Result<String, String>, Vec<ChatEffect>) {
        let mut effects = Vec::new();
        let reply = self.apply_rollback(context, target, editor_text, &mut effects);
        (reply, self.finish_effects(effects))
    }

    fn apply_rollback(
        &mut self,
        context: &Context,
        target: NotificationId,
        editor_text: String,
        effects: &mut Vec<ChatEffect>,
    ) -> Result<String, String> {
        tracing::trace!(?target, "Handling rollback");
        // A compaction in flight captured the pre-rollback history. Cancel it
        // so a late result cannot overwrite the history being restored.
        if let Some(compaction) = self.in_flight_compaction.take() {
            compaction.request_cancel(CancellationCause::Rollback);
        }
        // The inputs to drop, and the id to truncate the log from. `None` when
        // the target is not eligible.
        let dropped: Option<(Option<NotificationId>, Vec<AiInput>)> = if let Some(index) = self
            .records
            .iter()
            .position(|record| record.contains(target))
        {
            // The target is in a completed turn: restore history to before it
            // and drop it and everything newer, committing nothing new. Any
            // turn in flight postdates it and is cancelled.
            if let Some(in_flight) = self.in_flight.take() {
                in_flight.request_cancel(CancellationCause::Rollback);
            }
            let dropped_records = self.records.split_off(index);
            self.history = dropped_records[0].history_before.clone();
            self.knowledge_versions = dropped_records[0].knowledge_before.clone();
            self.newest_processed_urgent_announcement_id =
                dropped_records[0].newest_processed_urgent_announcement_id_before;
            self.newest_processed_mundane_announcement_id =
                dropped_records[0].newest_processed_mundane_announcement_id_before;
            self.announcement_progress_unpersisted = false;
            self.notes = self
                .notes
                .merged_for_rollback(&dropped_records[0].notes_before);
            let mut inputs: Vec<AiInput> = dropped_records
                .iter()
                .flat_map(|record| record.inputs.iter().cloned())
                .collect();
            inputs.extend(self.queue.drain(..));
            Some((dropped_records[0].first_notification(), inputs))
        } else if let Some(position) = self
            .queue
            .iter()
            .position(|input| input.notification_id() == Some(target))
        {
            // The target is still queued. History is untouched. If it is part
            // of the batch in flight, that turn is cancelled and the whole
            // queue goes; otherwise the turn in flight is left alone.
            let in_flight_batch = self
                .in_flight
                .as_ref()
                .is_some_and(|f| position < f.prompt.included_inputs);
            let cut = if in_flight_batch {
                if let Some(in_flight) = self.in_flight.take() {
                    in_flight.request_cancel(CancellationCause::Rollback);
                }
                0
            } else {
                position
            };
            let inputs: Vec<AiInput> = self.queue.split_off(cut).into_iter().collect();
            let first_notification = inputs.iter().find_map(AiInput::notification_id);
            Some((first_notification, inputs))
        } else {
            None
        };

        let Some((first_notification, inputs)) = dropped else {
            return Err(
                "This message is too old to roll back, or has already been rolled back.".to_owned(),
            );
        };

        crate::telemetry::emit(
            "rollback_applied",
            serde_json::json!({
                "dropped_inputs": inputs.len(), "history_messages_after": self.history.len(),
                "profile_id": context.configuration.as_ref().ok()
                    .and_then(Option::as_ref).map(|configuration| configuration.id.as_str()),
            }),
        );
        if let Some(from) = first_notification {
            self.automatic_prompt_targets.retain(|id| id.0 < from.0);
            effects.push(ChatEffect::TruncateLog(from));
        }
        let reply = combine_editor_text(&inputs, &editor_text);
        effects.push(ChatEffect::Notify(DisplayMessage::new(
            DisplayMessageKind::Status,
            "Conversation rolled back. This cannot be undone.",
        )));
        self.rolled_back_note_due = true;
        self.blocked = false;
        effects.push(ChatEffect::PersistChatState(
            self.persisted_state(context.next_note_id),
        ));
        if !self.queue.is_empty() {
            self.try_start_turn(context, effects, "conversation rollback");
        }
        Ok(reply)
    }
}

/// The text of the dropped user requests, in order, ahead of `editor_text`,
/// separated by two blank lines. Hidden inputs (those with no notification) are
/// not recovered.
fn combine_editor_text(inputs: &[AiInput], editor_text: &str) -> String {
    let dropped = inputs
        .iter()
        .filter_map(|input| match input {
            AiInput::UserRequest { text, id: Some(_) } => Some(text.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n\n\n");
    match (dropped.is_empty(), editor_text.is_empty()) {
        (true, _) => editor_text.to_owned(),
        (false, true) => dropped,
        (false, false) => format!("{dropped}\n\n\n{editor_text}"),
    }
}

#[cfg(test)]
mod tests;
