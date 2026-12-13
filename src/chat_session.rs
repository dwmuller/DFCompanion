//! The AI conversation as a state machine.
//!
//! A [`Session`] owns everything that decides what the AI is asked and when:
//! the queue of inputs waiting for the AI, the conversation history, the turn
//! in flight, whether processing is blocked, and the timers for automatic
//! turns. It performs no I/O and reads no clock. The worker feeds it
//! [`ChatEvent`]s along with a [`Context`] describing the outside world, and
//! carries out the [`ChatEffect`]s it returns. That keeps every interleaving of
//! player input, game events, timers and turn results testable without tasks,
//! timers or a provider.

use std::{collections::VecDeque, sync::Arc, time::Duration};

use name_variant::NamedVariant;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;
use tracing::instrument;

use crate::{
    ai::{
        build_prompt_with_notes, history_exceeds_hard_limit_with_notes,
        history_exceeds_snapshot_budget, is_no_comment, should_compact_with_notes,
        trace_compaction_decision, AiInput, CompactionOutput, History, PersistedChatState, Prompt,
        TurnError, TurnOutput,
    },
    ai_config::AiConfiguration,
    chat_commands::ClearTarget,
    events::GameEvent,
    game_state::GameClock,
    notes::{Note, NoteSource, Notes},
    notifications::{DisplayMessage, DisplayMessageKind, InputState, NotificationId},
    telemetry::CancellationCause,
};

/// How often to report pending-input diagnostics.
pub(crate) const PERIODIC_CHECK_INTERVAL: Duration = Duration::from_secs(30);
/// How long a game event may wait before the AI gets a turn that includes it.
pub(crate) const EVENT_FLUSH_DELAY: Duration = Duration::from_secs(5);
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

/// What the session needs to know about the world to handle an event.
#[derive(Clone, Debug)]
pub(crate) struct Context {
    pub now: Instant,
    /// The active AI configuration, if there is one.
    pub configuration: Result<Option<AiConfiguration>, String>,
    /// Whether the AI gets a turn shortly after game events arrive.
    pub event_turns: bool,
    /// Whether the AI gets a turn at regular intervals while the game runs.
    pub periodic_turns: bool,
    /// The next fortress-scoped note ID, captured when this event is handled.
    pub next_note_id: u64,
}

impl Context {
    fn has_configuration(&self) -> bool {
        matches!(self.configuration, Ok(Some(_)))
    }
}

/// Inputs to the chat session, representing events that the session needs to
/// handle.
#[derive(Debug, NamedVariant)]
pub(crate) enum ChatEvent {
    /// Something to ask the AI, which gets a turn right away. `id` is the id of
    /// the notification that displays it, if any.
    UserRequest {
        text: String,
        id: Option<NotificationId>,
    },
    /// Hidden orientation after restoring a fortress's saved chat state.
    StartupOrientation {
        text: String,
    },
    /// A game report for the AI. It waits for a turn started by something else
    /// or by the flush timer. `id` is the id of the notification that displays
    /// it, if any.
    Report {
        event: GameEvent,
        id: Option<NotificationId>,
    },
    /// An effective knowledge-library change, queued like a game report.
    KnowledgeUpdate {
        changes: crate::knowledge::KnowledgeChanges,
        id: Option<NotificationId>,
    },
    /// A chat snapshot finished saving in the current fortress.
    ChatStateSaved {
        state: PersistedChatState,
        success: bool,
    },
    /// The time to flush game reports arrived. See [`Session::flush_deadline`].
    FlushDue,
    /// The time for a periodic check arrived. See [`Session::check_deadline`].
    CheckDue,
    /// A session-validated observation of the game clock.
    GameClockObserved(GameClock),
    /// The browser changed automatic-turn settings.
    AutomaticTurnsChanged,
    /// A turn started by [`ChatEffect::StartTurn`] ended.
    TurnFinished {
        turn_id: u64,
        result: Result<TurnOutput, TurnError>,
    },
    /// A compaction started by [`ChatEffect::StartCompaction`] ended.
    /// `compaction_id` must match the one the effect carried, or this is a
    /// stale result and is ignored.
    CompactionFinished {
        compaction_id: u64,
        result: Result<CompactionOutput, TurnError>,
    },
    /// Cancel the turn in flight, if there is one. Its inputs go back to pending.
    #[allow(dead_code, reason = "Used in tests.")] // TODO: Verify need.
    CancelTurn,
    /// Cancel hidden inputs, such as the fortress orientation prompt, which
    /// have not started or are in an entirely hidden in-flight turn.
    CancelUnnotifiedTurn,
    /// Pause or resume Companion AI work without discarding pending inputs.
    SetPaused(bool),
    /// The player asked to resume after processing was blocked.
    Resume,
    /// The player is adding a note through `/remember`.
    RememberNote {
        id: String,
        text: String,
    },
    /// The player is deleting a note through `/forget`.
    ForgetNote {
        id: String,
    },
    BeginClear,
    FinishClear {
        target: Option<ClearTarget>,
    },
    RestartPending,
    /// Roll the conversation back to just before the turn containing `target`.
    /// The AI's history is restored to what it was before that turn, every
    /// input from that turn onward (user requests and game reports, processed or
    /// still queued) is dropped, and the log is truncated at the turn's first
    /// notification. The text of the dropped user requests is prepended to
    /// `editor_text` in the reply. `target` is the notification id of a user
    /// input; if it is no longer eligible, the reply is an error.
    Rollback {
        target: NotificationId,
        editor_text: String,
    },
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
    /// Run a turn. Report its end with [`Event::TurnFinished`] and the same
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
    /// [`Event::CompactionFinished`] and the same `compaction_id`. Cancelled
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
    /// Show the chat state to the player.
    PublishChatState(ChatState),
    /// Show the rollback floor to the player: the id of the oldest
    /// notification still eligible for a rollback, if any.
    PublishRollbackFloor(Option<NotificationId>),
    /// Remove every log entry at or after this id. Irrecoverable.
    TruncateLog(NotificationId),
    /// Show the combined editor text in the reply to a rollback, or an error
    /// if the rollback could not be performed (for example, a stale target).
    ReplyEditorText(Result<String, String>),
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
/// Decides when when AI runs, tracks turns for rollback, and manages history
/// compaction. Uses a turn-dispatch pattern to facilitate testing.
pub(crate) struct ChatSession {
    /// Inputs for the AI, oldest first.
    queue: VecDeque<AiInput>,
    history: History,
    notes: Notes,
    knowledge_versions: Option<Arc<crate::knowledge::KnowledgeVersions>>,
    newest_processed_urgent_announcement_id: Option<i64>,
    newest_processed_mundane_announcement_id: Option<i64>,
    saved_newest_processed_urgent_announcement_id: Option<i64>,
    saved_newest_processed_mundane_announcement_id: Option<i64>,
    announcement_progress_unpersisted: bool,
    /// Completed turns, oldest first, for rollback. At most
    /// [`MAX_TURN_RECORDS`].
    records: VecDeque<TurnRecord>,
    in_flight: Option<InFlight>,
    /// A compaction job in flight, if any.
    in_flight_compaction: Option<InFlightCompaction>,
    /// History-growing turns allowed after compaction before applying the soft
    /// threshold again. Hard exhaustion overrides this.
    compaction_cooldown_turns: usize,
    blocked: bool,
    paused: bool,
    clearing: bool,
    /// Whether the next turn should carry the "the conversation was rolled
    /// back" note. Cleared once a turn that included it succeeds.
    rolled_back_note_due: bool,
    /// The saved and current game dates for the one-time note after durable
    /// history is restored.
    restoration_note_dates: Option<(String, String)>,
    next_turn_id: u64,
    next_compaction_id: u64,
    flush_at: Option<Instant>,
    next_check: Instant,
    periodic_enabled: bool,
    last_game_day: Option<(u32, u32, u32)>,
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
    pub fn new(now: Instant) -> Self {
        Self {
            queue: VecDeque::new(),
            history: History::default(),
            notes: Notes::with_fort_history(),
            knowledge_versions: None,
            newest_processed_urgent_announcement_id: None,
            newest_processed_mundane_announcement_id: None,
            saved_newest_processed_urgent_announcement_id: None,
            saved_newest_processed_mundane_announcement_id: None,
            announcement_progress_unpersisted: false,
            records: VecDeque::new(),
            in_flight: None,
            in_flight_compaction: None,
            compaction_cooldown_turns: 0,
            blocked: false,
            paused: false,
            clearing: false,
            rolled_back_note_due: false,
            restoration_note_dates: None,
            next_turn_id: 0,
            next_compaction_id: 0,
            flush_at: None,
            next_check: now + PERIODIC_CHECK_INTERVAL,
            periodic_enabled: false,
            last_game_day: None,
            published: ChatState::Idle,
            published_floor: None,
        }
    }

    pub(crate) fn chat_state(&self) -> ChatState {
        if self.paused {
            ChatState::Paused
        } else if self.blocked {
            ChatState::Blocked
        } else if self.in_flight.is_some() {
            ChatState::Processing
        } else {
            ChatState::Idle
        }
    }

    pub(crate) fn notes(&self) -> &Notes {
        &self.notes
    }

    pub(crate) fn set_knowledge_versions(&mut self, versions: crate::knowledge::KnowledgeVersions) {
        self.knowledge_versions = Some(Arc::new(versions));
    }

    pub(crate) fn shared_knowledge_versions(
        &self,
    ) -> Option<Arc<crate::knowledge::KnowledgeVersions>> {
        self.knowledge_versions.clone()
    }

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

    /// Installs validated chat state for the current site and makes the next
    /// prompt explain the possible gap between the saved and live game dates.
    pub(crate) fn restore_chat_state(
        &mut self,
        history: History,
        mut notes: Notes,
        saved_game_date: String,
        current_game_date: String,
    ) -> Result<(), String> {
        notes.ensure_fort_history()?;
        self.history = history;
        self.notes = notes;
        self.restoration_note_dates = Some((saved_game_date, current_game_date));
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
        }
    }

    /// Discards all state belonging to the previous fortress. Operation IDs
    /// remain monotonic so a late result from cancelled work cannot be
    /// mistaken for work in the new session.
    pub(crate) fn reset_for_fortress(&mut self, now: Instant) {
        self.clear_flush("fortress_reset");
        if let Some(in_flight) = &self.in_flight {
            in_flight.request_cancel(CancellationCause::FortressChanged);
        }
        if let Some(compaction) = &self.in_flight_compaction {
            compaction.request_cancel(CancellationCause::FortressChanged);
        }
        let paused = self.paused;
        let periodic_enabled = self.periodic_enabled;
        let next_turn_id = self.next_turn_id;
        let next_compaction_id = self.next_compaction_id;
        *self = Self::new(now);
        self.paused = paused;
        self.periodic_enabled = periodic_enabled;
        self.published = self.chat_state();
        self.next_turn_id = next_turn_id;
        self.next_compaction_id = next_compaction_id;
    }

    /// When to send [`Event::FlushDue`], if a flush is waiting.
    pub(crate) fn flush_deadline(&self) -> Option<Instant> {
        self.flush_at
    }

    /// When to send [`Event::CheckDue`].
    pub(crate) fn check_deadline(&self) -> Instant {
        self.next_check
    }

    pub(crate) fn pending_report_count(&self) -> usize {
        self.queue
            .iter()
            .filter(|i| {
                matches!(
                    i,
                    AiInput::GameReport { .. } | AiInput::KnowledgeUpdate { .. }
                )
            })
            .count()
    }

    #[cfg(test)]
    pub(crate) fn history(&self) -> &History {
        &self.history
    }

    #[cfg(test)]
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

    pub(crate) fn has_pending_knowledge_changes(&self) -> bool {
        self.queue
            .iter()
            .any(|input| matches!(input, AiInput::KnowledgeUpdate { .. }))
    }

    pub(crate) fn pending_user_message_count(&self) -> usize {
        self.queue.iter().filter(|i| i.is_request()).count()
    }

    fn schedule_flush(&mut self, context: &Context, source: &'static str) {
        if !self.paused && self.flush_at.is_none() {
            self.flush_at = Some(context.now + EVENT_FLUSH_DELAY);
            tracing::debug!(
                source,
                pending_reports = self.pending_report_count(),
                event_turns = context.event_turns,
                "Scheduled report flush"
            );
        }
    }

    fn clear_flush(&mut self, reason: &'static str) {
        if self.flush_at.take().is_some() {
            tracing::debug!(
                reason,
                pending_reports = self.pending_report_count(),
                "Cleared report flush"
            );
        }
    }

    fn trace_pending_reports(&self, context: &Context) {
        if !tracing::enabled!(tracing::Level::DEBUG) {
            return;
        }
        let pending_reports = self.pending_report_count();
        if pending_reports == 0 {
            return;
        }
        let flush_deadline = match self.flush_at {
            None => "absent",
            Some(deadline) if deadline <= context.now => "due",
            Some(_) => "future",
        };
        tracing::debug!(
            pending_reports,
            flush_deadline,
            event_turns = context.event_turns,
            periodic_turns = context.periodic_turns,
            configuration_available = context.has_configuration(),
            configuration_error = context.configuration.is_err(),
            paused = self.paused,
            blocked = self.blocked,
            clearing = self.clearing,
            turn_in_flight = self.in_flight.is_some(),
            compaction_in_flight = self.in_flight_compaction.is_some(),
            "Pending report dispatch state"
        );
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

    fn observe_game_clock(
        &mut self,
        context: &Context,
        clock: GameClock,
        effects: &mut Vec<ChatEffect>,
    ) {
        if !context.periodic_turns {
            return;
        }
        let Some(last_day) = self.last_game_day else {
            self.last_game_day = Some(clock.day);
            return;
        };
        if clock.day < last_day {
            self.remove_queued_check_in();
            if let Some(flight) = &mut self.in_flight {
                flight.discard_check_in_on_failure = true;
            }
            self.last_game_day = Some(clock.day);
            return;
        }
        if clock.paused {
            return;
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
        let already_pending = pending.is_some();
        if let Some(game_date) = pending {
            *game_date = clock.date.clone();
        }
        if clock.day > last_day && context.has_configuration() {
            self.last_game_day = Some(clock.day);
            if !already_pending {
                self.queue.push_back(AiInput::PeriodicCheck {
                    game_date: clock.date,
                });
            }
            self.try_start_turn(context, effects);
        }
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

    /// Handles an event and returns what the caller has to do about it, in order.
    pub(crate) fn handle(&mut self, context: &Context, event: ChatEvent) -> Vec<ChatEffect> {
        let mut effects = Vec::new();
        self.step(context, event, &mut effects);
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

    #[instrument(level = "trace", skip_all, fields(event = event.variant_name()))]
    fn step(&mut self, context: &Context, event: ChatEvent, effects: &mut Vec<ChatEffect>) {
        match event {
            ChatEvent::UserRequest { .. } | ChatEvent::StartupOrientation { .. } => {
                let input = match event {
                    ChatEvent::UserRequest { text, id } => AiInput::UserRequest { text, id },
                    ChatEvent::StartupOrientation { text } => AiInput::StartupOrientation { text },
                    _ => unreachable!(),
                };
                tracing::trace!(
                    user_request_id = ?input.notification_id(),
                    "Handling user request"
                );
                self.queue.push_back(input);
                self.clear_flush("user_request");
                self.next_check = context.now + PERIODIC_CHECK_INTERVAL;
                self.try_start_turn(context, effects);
            }
            ChatEvent::Report { event, id } => {
                tracing::trace!(
                    notification_id = ?id,
                    "Handling game report"
                );
                self.queue.push_back(AiInput::GameReport { event, id });
                self.schedule_flush(context, "game_report");
            }
            ChatEvent::KnowledgeUpdate { changes, id } => {
                self.queue
                    .push_back(AiInput::KnowledgeUpdate { changes, id });
                self.schedule_flush(context, "knowledge_update");
            }
            ChatEvent::ChatStateSaved { state, success } => {
                let save_is_current = state.history == self.history
                    && state.newest_processed_urgent_announcement_id
                        == self.newest_processed_urgent_announcement_id
                    && state.newest_processed_mundane_announcement_id
                        == self.newest_processed_mundane_announcement_id;
                if success {
                    self.saved_newest_processed_urgent_announcement_id =
                        state.newest_processed_urgent_announcement_id;
                    self.saved_newest_processed_mundane_announcement_id =
                        state.newest_processed_mundane_announcement_id;
                    self.announcement_progress_unpersisted = self
                        .newest_processed_urgent_announcement_id
                        != self.saved_newest_processed_urgent_announcement_id
                        || self.newest_processed_mundane_announcement_id
                            != self.saved_newest_processed_mundane_announcement_id;
                } else if save_is_current && self.announcement_progress_unpersisted {
                    self.newest_processed_urgent_announcement_id =
                        self.saved_newest_processed_urgent_announcement_id;
                    self.newest_processed_mundane_announcement_id =
                        self.saved_newest_processed_mundane_announcement_id;
                    self.announcement_progress_unpersisted = false;
                }
            }
            ChatEvent::FlushDue => {
                self.trace_pending_reports(context);
                self.clear_flush("flush_due");
                if context.event_turns
                    && !self.paused
                    && !self.blocked
                    && context.has_configuration()
                {
                    self.next_check = context.now + PERIODIC_CHECK_INTERVAL;
                    self.try_start_turn(context, effects);
                }
            }
            ChatEvent::CheckDue => {
                self.trace_pending_reports(context);
                self.next_check = context.now + PERIODIC_CHECK_INTERVAL;
            }
            ChatEvent::GameClockObserved(clock) => {
                self.observe_game_clock(context, clock, effects);
            }
            ChatEvent::AutomaticTurnsChanged => {
                if self.periodic_enabled != context.periodic_turns {
                    self.periodic_enabled = context.periodic_turns;
                    self.last_game_day = None;
                    if !self.periodic_enabled {
                        self.remove_queued_check_in();
                        if let Some(flight) = &mut self.in_flight {
                            flight.discard_check_in_on_failure = true;
                        }
                    }
                }
            }
            ChatEvent::TurnFinished { turn_id, result } => {
                tracing::trace!(
                    turn_id,
                    successful = result.is_ok(),
                    "Handling turn finished event"
                );
                self.finish_turn(context, turn_id, result, effects)
            }
            ChatEvent::CompactionFinished {
                compaction_id,
                result,
            } => {
                tracing::trace!(compaction_id, "Handling compaction finished event");
                self.finish_compaction(context, compaction_id, result, effects)
            }
            ChatEvent::CancelTurn => {
                if let Some(in_flight) = &self.in_flight {
                    in_flight.request_cancel(CancellationCause::PlayerCancel);
                }
            }
            ChatEvent::CancelUnnotifiedTurn => {
                let in_flight_inputs = self
                    .in_flight
                    .as_ref()
                    .map_or(0, |in_flight| in_flight.prompt.included_inputs);
                let mut index = 0;
                self.queue.retain(|input| {
                    let keep = index < in_flight_inputs
                        || !(matches!(input, AiInput::PeriodicCheck { .. })
                            || input.is_request() && input.notification_id().is_none());
                    index += 1;
                    keep
                });
                if let Some(in_flight) = &mut self.in_flight {
                    let all_unnotified = self
                        .queue
                        .iter()
                        .take(in_flight.prompt.included_inputs)
                        .all(|input| input.notification_id().is_none());
                    if all_unnotified {
                        in_flight.discard_on_cancel = true;
                        in_flight.request_cancel(CancellationCause::HiddenInputRemoved);
                    }
                }
            }
            ChatEvent::SetPaused(paused) => {
                if self.paused == paused {
                    return;
                }
                self.paused = paused;
                if paused {
                    self.clear_flush("paused");
                    if let Some(in_flight) = self.in_flight.take() {
                        in_flight.request_cancel(CancellationCause::Paused);
                        if let Some(through) = in_flight.prompt.through {
                            effects.push(ChatEffect::TransitionInputs {
                                through,
                                from: InputState::Processing,
                                to: InputState::Pending,
                            });
                        }
                        if in_flight.discard_check_in_on_failure {
                            self.remove_check_in_prefix(in_flight.prompt.included_inputs);
                        }
                        self.coalesce_check_ins();
                    }
                    if let Some(compaction) = self.in_flight_compaction.take() {
                        compaction.request_cancel(CancellationCause::Paused);
                    }
                } else if !self.queue.is_empty() && !matches!(context.configuration, Ok(None)) {
                    self.try_start_turn(context, effects);
                }
            }
            ChatEvent::Resume => {
                if !self.clearing {
                    self.blocked = false;
                }
            }
            ChatEvent::BeginClear => {
                self.clearing = true;
                self.last_game_day = None;
                if let Some(in_flight) = self.in_flight.take() {
                    in_flight.request_cancel(CancellationCause::Clear);
                    if let Some(through) = in_flight.prompt.through {
                        effects.push(ChatEffect::TransitionInputs {
                            through,
                            from: InputState::Processing,
                            to: InputState::Pending,
                        });
                    }
                }
                self.remove_queued_check_in();
                if let Some(compaction) = self.in_flight_compaction.take() {
                    compaction.request_cancel(CancellationCause::Clear);
                }
            }
            ChatEvent::FinishClear { target } => {
                self.clearing = false;
                if let Some(target) = target {
                    if matches!(target, ClearTarget::History | ClearTarget::All) {
                        self.history = History::default();
                        self.restoration_note_dates = None;
                        self.compaction_cooldown_turns = 0;
                    }
                    if matches!(target, ClearTarget::Notes | ClearTarget::All) {
                        self.notes = Notes::with_fort_history();
                    }
                    self.records.clear();
                    self.rolled_back_note_due = false;
                    self.blocked = false;
                } else {
                    self.blocked = true;
                }
            }
            ChatEvent::RestartPending => {
                if self.pending_user_message_count() > 0 {
                    self.try_start_turn(context, effects);
                }
            }
            ChatEvent::RememberNote { id, text } => {
                tracing::debug!(note_id = %id, note_bytes = text.len(), "Processing player note creation");
                let result = Note::new(id.clone(), text, NoteSource::Player)
                    .and_then(|note| self.notes.add(note));
                match result {
                    Ok(()) => {
                        let invalid_high_water_mark = self
                            .notes
                            .next_id_floor()
                            .map_or(true, |minimum| context.next_note_id < minimum);
                        let snapshot_too_large = self
                            .persisted_state(context.next_note_id)
                            .exceeds_snapshot_limit();
                        if invalid_high_water_mark || snapshot_too_large {
                            self.notes.remove(&id);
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
                                note_count = self.notes.iter().count(),
                                next_note_id = context.next_note_id,
                                "Player note committed in memory; requesting persistence"
                            );
                            effects.push(ChatEffect::Notify(DisplayMessage::new(
                                DisplayMessageKind::Status,
                                format!("Saved note {id}."),
                            )));
                            effects.push(ChatEffect::PersistChatState(
                                self.persisted_state(context.next_note_id),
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
            }
            ChatEvent::ForgetNote { id } => {
                if self.notes.forget(&id).is_some() {
                    tracing::debug!(
                        note_id = %id,
                        note_count = self.notes.iter().count(),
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
                        self.persisted_state(context.next_note_id),
                    ));
                } else {
                    tracing::debug!(note_id = %id, "Player requested removal of a missing note");
                    effects.push(ChatEffect::Notify(DisplayMessage::new(
                        DisplayMessageKind::Warning,
                        format!("Note {id} was not found."),
                    )));
                }
            }
            ChatEvent::Rollback {
                target,
                editor_text,
            } => {
                if self.clearing {
                    effects.push(ChatEffect::ReplyEditorText(Err(
                        "Cannot roll back while chat data is being cleared.".to_owned(),
                    )));
                    return;
                }
                tracing::trace!(?target, "Handling rollback event");
                self.rollback(context, target, editor_text, effects);
            }
        }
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
    fn try_start_turn(&mut self, context: &Context, effects: &mut Vec<ChatEffect>) {
        if self.clearing
            || self.paused
            || self.blocked
            || self.in_flight.is_some()
            || self.in_flight_compaction.is_some()
        {
            if tracing::enabled!(tracing::Level::DEBUG) && self.pending_report_count() > 0 {
                tracing::debug!(
                    pending_reports = self.pending_report_count(),
                    paused = self.paused,
                    blocked = self.blocked,
                    clearing = self.clearing,
                    turn_in_flight = self.in_flight.is_some(),
                    compaction_in_flight = self.in_flight_compaction.is_some(),
                    "Report turn could not start"
                );
            }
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
                queued_player_messages = self.pending_user_message_count(),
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
        let Some(prompt) = build_prompt_with_notes(
            &self.history,
            &self.queue,
            &configuration,
            self.rolled_back_note_due,
            self.restoration_note_dates
                .as_ref()
                .map(|(saved, current)| (saved.as_str(), current.as_str())),
            &self.notes,
        ) else {
            return;
        };
        let turn_id = self.next_turn_id;
        self.next_turn_id += 1;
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

    /// Starts a compaction job that reports back with
    /// [`Event::CompactionFinished`].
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
                while self.records.len() > MAX_TURN_RECORDS {
                    self.records.pop_front();
                }
                if prompt.included_rollback_note {
                    self.rolled_back_note_due = false;
                }
                if prompt.included_restoration_note {
                    self.restoration_note_dates = None;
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
                if !self.queue.is_empty()
                    || history_exceeds_snapshot_budget(&self.history)
                    || self
                        .persisted_state(context.next_note_id)
                        .exceeds_snapshot_limit()
                {
                    self.try_start_turn(context, effects);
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
                if !self.queue.is_empty() {
                    self.try_start_turn(context, effects);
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

    /// Rolls the conversation back to just before the turn containing
    /// `target`. See [`Event::Rollback`].
    fn rollback(
        &mut self,
        context: &Context,
        target: NotificationId,
        editor_text: String,
        effects: &mut Vec<ChatEffect>,
    ) {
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
            effects.push(ChatEffect::ReplyEditorText(Err(
                "This message is too old to roll back, or has already been rolled back.".to_owned(),
            )));
            return;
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
            effects.push(ChatEffect::TruncateLog(from));
        }
        effects.push(ChatEffect::ReplyEditorText(Ok(combine_editor_text(
            &inputs,
            &editor_text,
        ))));
        effects.push(ChatEffect::Notify(DisplayMessage::new(
            DisplayMessageKind::Status,
            "Conversation rolled back. This cannot be undone.",
        )));
        self.rolled_back_note_due = true;
        self.blocked = false;
        effects.push(ChatEffect::PersistChatState(
            self.persisted_state(context.next_note_id),
        ));
        if !self.queue.iter().any(|input| {
            matches!(
                input,
                AiInput::GameReport { .. } | AiInput::KnowledgeUpdate { .. }
            )
        }) {
            self.clear_flush("rollback");
        }
        if !self.queue.is_empty() {
            self.try_start_turn(context, effects);
        }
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
