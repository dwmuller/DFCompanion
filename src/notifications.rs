use std::collections::VecDeque;
use tokio::sync::broadcast;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DisplayMessageKind {
    User,
    Companion,
    /// A prompt sent to the AI that contained no explicit player or companion text.
    Automatic,
    Status,
    Warning,
    Diagnostic,
    Command,
    Tracing,
}

impl DisplayMessageKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::User => "You",
            Self::Companion => "Companion",
            Self::Automatic => "Automatic prompt",
            Self::Status => "Status",
            Self::Warning => "Warning",
            Self::Diagnostic => "Diagnostic",
            Self::Command => "Command",
            Self::Tracing => "Tracing",
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Self::User => "user",
            Self::Companion => "companion",
            Self::Automatic => "automatic",
            Self::Status => "status",
            Self::Warning => "warning",
            Self::Diagnostic => "diagnostic",
            Self::Command => "command",
            Self::Tracing => "tracing",
        }
    }

    pub fn is_markdown(self) -> bool {
        matches!(self, Self::User | Self::Companion)
    }
}

/// Where a message that is also an input to the AI stands in the AI's queue.
///
/// Inputs are processed strictly in order from the head of the queue, so at any
/// time the `Done` inputs precede the `Processing` ones, which precede the
/// `Pending` ones. The state of a run of inputs is therefore changed by naming
/// the last notification id in the run (see
/// [`NotificationHistory::transition_inputs`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InputState {
    /// Queued; not yet part of a turn sent to the AI.
    Pending,
    /// Part of the turn currently being processed.
    Processing,
    /// Consumed by a successfully completed turn.
    Done,
}

impl InputState {
    /// A stable, lowercase identifier for use in HTML attributes.
    pub fn key(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Processing => "processing",
            Self::Done => "done",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DisplayMessage {
    kind: DisplayMessageKind,
    text: String,
    beep: bool,
    /// `None` unless this message is also an input to the AI.
    input_state: Option<InputState>,
    /// Bytes at the start of `text` added by DFCompanion, such as prompt framing.
    automatic_prefix_len: usize,
    /// Bytes at the end of `text` added by DFCompanion, such as automatic context.
    automatic_suffix_len: usize,
}

impl DisplayMessage {
    pub fn new(kind: DisplayMessageKind, text: impl Into<String>) -> Self {
        Self {
            kind,
            text: text.into(),
            beep: false,
            input_state: None,
            automatic_prefix_len: 0,
            automatic_suffix_len: 0,
        }
    }

    /// Creates a normally-hidden card for a fully automatic prompt sent to the AI.
    pub fn automatic_prompt(text: impl Into<String>) -> Self {
        let text = text.into();
        let len = text.len();
        Self {
            kind: DisplayMessageKind::Automatic,
            text,
            beep: false,
            input_state: None,
            automatic_prefix_len: len,
            automatic_suffix_len: 0,
        }
    }

    pub fn with_beep(mut self, beep: bool) -> Self {
        self.beep = beep;
        self
    }

    pub fn with_automatic_prefix_len(mut self, len: usize) -> Self {
        self.automatic_prefix_len = len;
        self
    }

    pub fn with_automatic_suffix_len(mut self, len: usize) -> Self {
        self.automatic_suffix_len = len;
        self
    }

    /// Marks the message as an AI input in the given state.
    pub fn with_input_state(mut self, state: InputState) -> Self {
        self.set_input_state(state);
        self
    }

    pub fn kind(&self) -> DisplayMessageKind {
        self.kind
    }

    /// The explicit text: what the player typed or the companion said for the
    /// player, excluding any automatic text around it.
    pub fn explicit_text(&self) -> &str {
        &self.text[self.automatic_prefix_len..self.text.len() - self.automatic_suffix_len]
    }

    pub fn automatic_prefix(&self) -> &str {
        &self.text[..self.automatic_prefix_len]
    }

    pub fn automatic_suffix(&self) -> &str {
        &self.text[self.text.len() - self.automatic_suffix_len..]
    }

    /// Replaces the automatic text surrounding the message's explicit text.
    pub fn set_automatic_text(&mut self, prefix: &str, suffix: &str) {
        let explicit_start = self.automatic_prefix_len;
        let explicit_end = self.text.len() - self.automatic_suffix_len;
        let mut text =
            String::with_capacity(prefix.len() + suffix.len() + explicit_end - explicit_start);
        text.push_str(prefix);
        text.push_str(&self.text[explicit_start..explicit_end]);
        text.push_str(suffix);
        self.text = text;
        self.automatic_prefix_len = prefix.len();
        self.automatic_suffix_len = suffix.len();
    }

    pub fn beep(&self) -> bool {
        self.beep
    }

    pub fn input_state(&self) -> Option<InputState> {
        self.input_state
    }

    pub fn set_input_state(&mut self, state: InputState) {
        self.input_state = Some(state);
    }
}

#[derive(Clone)]
pub struct Notifier {
    history: NotificationHistory,
}

impl Notifier {
    pub fn new(history: NotificationHistory) -> Self {
        Self { history }
    }
    /// Sends a notification and returns its assigned id.
    pub fn notify(&self, message: DisplayMessage) -> NotificationId {
        self.history.push(message)
    }

    /// See [`NotificationHistory::transition_inputs`].
    pub fn transition_inputs(
        &self,
        through: NotificationId,
        from: InputState,
        to: InputState,
    ) -> usize {
        self.history.transition_inputs(through, from, to)
    }
}

/// What a live subscriber receives: a new message, a state change to an
/// already-delivered message, notice that an existing message's content
/// changed (for example, automatic prompt text was attached), or notice that
/// the log was truncated and the epoch moved on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HistoryEvent {
    Added(u64, DisplayMessage),
    StateChanged(u64, InputState),
    /// The message's rendered content changed; re-render it in place.
    Updated(u64, DisplayMessage),
    /// The log was truncated; this is the new epoch. Everything the
    /// subscriber has seen before this point may no longer be valid and
    /// should be discarded in favor of a fresh backlog.
    Reset(u64),
}

/// Keeps recent UI notifications so a page that reloads (for example after
/// visiting the configuration page) can replay the conversation.
#[derive(Clone)]
pub struct NotificationHistory {
    inner: std::sync::Arc<std::sync::Mutex<HistoryState>>,
    live_tx: broadcast::Sender<HistoryEvent>,
}

#[derive(Default)]
struct HistoryState {
    entries: VecDeque<(u64, DisplayMessage)>,
    last_id: u64,
    /// Incremented each time [`NotificationHistory::truncate_from`] removes
    /// entries, so stale ids from before a truncation are never mistaken for
    /// ids in the current log.
    epoch: u64,
}

pub const NOTIFICATION_HISTORY_LIMIT: usize = 500;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct NotificationId(pub u64);

impl std::fmt::Display for NotificationId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "NotificationId({})", self.0)
    }
}

/// What a caller gets back from [`NotificationHistory::subscribe_from`]: the
/// messages to replay, a receiver for what comes after them, the current
/// epoch, and whether the caller's own last-known epoch was stale (in which
/// case `backlog` is everything, not just what follows the caller's `after`).
pub struct Subscription {
    pub backlog: Vec<(u64, DisplayMessage)>,
    pub receiver: broadcast::Receiver<HistoryEvent>,
    pub epoch: u64,
    pub reset: bool,
}

impl NotificationHistory {
    pub fn new() -> Self {
        Self {
            inner: Default::default(),
            live_tx: broadcast::channel(128).0,
        }
    }

    fn push(&self, message: DisplayMessage) -> NotificationId {
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if inner.entries.len() == NOTIFICATION_HISTORY_LIMIT {
            inner.entries.pop_front();
        }
        inner.last_id += 1;
        let id = inner.last_id;
        inner.entries.push_back((id, message.clone()));
        // Sent under the lock so subscribers never see a gap or a duplicate.
        let _ = self.live_tx.send(HistoryEvent::Added(id, message));
        NotificationId(id)
    }

    /// Moves every AI input with an id up to and including `through` that is in
    /// state `from` to state `to`, and returns how many changed. Messages that
    /// are not AI inputs (no input state) are left alone, as are inputs in
    /// other states. Ids increase along the history, so the scan stops at the
    /// watermark. Each change is broadcast so connected browsers can update
    /// the message they already rendered instead of waiting for a reconnect.
    pub fn transition_inputs(
        &self,
        through: NotificationId,
        from: InputState,
        to: InputState,
    ) -> usize {
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let mut changed_ids = Vec::new();
        for (id, message) in inner.entries.iter_mut() {
            if *id > through.0 {
                break;
            }
            if message.input_state() == Some(from) {
                message.set_input_state(to);
                changed_ids.push(*id);
            }
        }
        // Sent under the lock, same as `push`, so subscribers never see a
        // state that is already stale by the time they receive it.
        for id in &changed_ids {
            let _ = self.live_tx.send(HistoryEvent::StateChanged(*id, to));
        }
        changed_ids.len()
    }

    /// Replaces the automatic text surrounding an existing message's explicit
    /// text, broadcasting the updated message so subscribers re-render it in
    /// place. Returns false if the message is no longer retained.
    pub fn set_automatic_text(&self, id: NotificationId, prefix: &str, suffix: &str) -> bool {
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let Some((_, message)) = inner
            .entries
            .iter_mut()
            .find(|(entry_id, _)| *entry_id == id.0)
        else {
            return false;
        };
        if message.automatic_prefix() == prefix && message.automatic_suffix() == suffix {
            return true;
        }
        message.set_automatic_text(prefix, suffix);
        let updated = message.clone();
        let _ = self.live_tx.send(HistoryEvent::Updated(id.0, updated));
        true
    }

    /// Removes every entry with an id at or after `from`, including non-AI
    /// messages, and moves to a new epoch. Returns how many entries were
    /// removed. Ids are never reused and nothing may assume the remaining
    /// ids are contiguous.
    pub fn truncate_from(&self, from: NotificationId) -> usize {
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let kept = inner
            .entries
            .iter()
            .take_while(|(id, _)| *id < from.0)
            .count();
        let removed = inner.entries.len() - kept;
        inner.entries.truncate(kept);
        inner.epoch += 1;
        let epoch = inner.epoch;
        // Sent under the lock so a subscriber can never receive a message
        // from before the cut after already having been told to reset.
        let _ = self.live_tx.send(HistoryEvent::Reset(epoch));
        removed
    }

    /// Clears every displayed message while preserving notification IDs and
    /// the live subscription channel. Connected clients rebuild from the new
    /// epoch instead of retaining a previous fortress's transcript.
    pub fn clear(&self) -> usize {
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let removed = inner.entries.len();
        inner.entries.clear();
        inner.epoch += 1;
        let epoch = inner.epoch;
        let _ = self.live_tx.send(HistoryEvent::Reset(epoch));
        removed
    }

    /// The recorded messages with an id greater than `after` (all of them when
    /// `after` is `None`) and a receiver for every message after those. Ids
    /// increase with each message, so a reconnecting browser can resume where
    /// it left off. Ignores epochs: callers that also need to detect a
    /// truncation that happened while disconnected should use
    /// [`Self::subscribe_from`] instead.
    pub fn subscribe(
        &self,
        after: Option<u64>,
    ) -> (
        Vec<(u64, DisplayMessage)>,
        broadcast::Receiver<HistoryEvent>,
    ) {
        let inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let backlog = inner
            .entries
            .iter()
            .filter(|(id, _)| after.is_none_or(|after| *id > after))
            .cloned()
            .collect();
        (backlog, self.live_tx.subscribe())
    }

    /// Like [`Self::subscribe`], but resets stale cursors when the epoch changes
    /// or history has been trimmed past them. A fresh connection gets the full
    /// backlog without a reset. The epoch check and backlog read are atomic
    /// with pushes and truncations.
    pub fn subscribe_from(&self, cursor: Option<(u64, u64)>) -> Subscription {
        let inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let epoch = inner.epoch;
        let after = match cursor {
            Some((client_epoch, id))
                if client_epoch == epoch
                    && inner
                        .entries
                        .front()
                        .is_none_or(|(first_id, _)| id >= first_id.saturating_sub(1)) =>
            {
                Some(id)
            }
            _ => None,
        };
        let reset = after.is_none() && cursor.is_some();
        let backlog = inner
            .entries
            .iter()
            .filter(|(id, _)| after.is_none_or(|after| *id > after))
            .cloned()
            .collect();
        Subscription {
            backlog,
            receiver: self.live_tx.subscribe(),
            epoch,
            reset,
        }
    }

    /// Formats the selected messages as Markdown. Automatic text is omitted
    /// unless `include_automatic` is set, in which case each of its paragraphs
    /// is italicized around the explicit text it accompanies, and fully
    /// automatic prompts are included as italicized paragraphs.
    pub fn display_history_markdown(
        &self,
        include_kind: impl Fn(DisplayMessageKind) -> bool,
        include_automatic: bool,
    ) -> String {
        let inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let mut previous_kind = None;
        let mut formatted = Vec::new();
        for (_, message) in inner
            .entries
            .iter()
            .filter(|(_, message)| include_kind(message.kind()))
        {
            let piece = message_markdown(message, include_automatic);
            if piece.is_empty() {
                continue;
            }
            let text = if previous_kind == Some(message.kind()) {
                piece
            } else {
                format!("**{}:**\n\n{}", message.kind().label(), piece)
            };
            previous_kind = Some(message.kind());
            formatted.push(text);
        }
        formatted.join("\n\n")
    }
}

fn message_markdown(message: &DisplayMessage, include_automatic: bool) -> String {
    let mut parts = Vec::new();
    if include_automatic {
        let prefix = italicize_paragraphs(message.automatic_prefix());
        if !prefix.is_empty() {
            parts.push(prefix);
        }
    }
    let explicit = message.explicit_text();
    if !explicit.is_empty() {
        parts.push(explicit.to_owned());
    }
    if include_automatic {
        let suffix = italicize_paragraphs(message.automatic_suffix());
        if !suffix.is_empty() {
            parts.push(suffix);
        }
    }
    parts.join("\n\n")
}

fn italicize_paragraphs(text: &str) -> String {
    text.split("\n\n")
        .map(str::trim)
        .filter(|paragraph| !paragraph.is_empty())
        .map(|paragraph| format!("*{paragraph}*"))
        .collect::<Vec<_>>()
        .join("\n\n")
}

impl Default for NotificationHistory {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input(history: &NotificationHistory, text: &str) -> NotificationId {
        history.push(
            DisplayMessage::new(DisplayMessageKind::User, text)
                .with_input_state(InputState::Pending),
        )
    }

    fn states(history: &NotificationHistory) -> Vec<Option<InputState>> {
        history
            .subscribe(None)
            .0
            .into_iter()
            .map(|(_, message)| message.input_state())
            .collect()
    }

    #[test]
    fn only_inputs_have_a_state() {
        let message = DisplayMessage::new(DisplayMessageKind::Status, "hi");
        assert_eq!(message.input_state(), None);
        assert_eq!(
            message.with_input_state(InputState::Pending).input_state(),
            Some(InputState::Pending)
        );
    }

    #[test]
    fn transition_moves_the_run_up_to_the_watermark_and_no_further() {
        let history = NotificationHistory::new();
        let a = input(&history, "a");
        history.push(DisplayMessage::new(
            DisplayMessageKind::Status,
            "not an input",
        ));
        let b = input(&history, "b");
        let _c = input(&history, "c");

        let changed = history.transition_inputs(b, InputState::Pending, InputState::Processing);

        assert_eq!(changed, 2);
        assert_eq!(a, NotificationId(1));
        assert_eq!(
            states(&history),
            vec![
                Some(InputState::Processing),
                None,
                Some(InputState::Processing),
                Some(InputState::Pending),
            ]
        );
    }

    #[test]
    fn transition_only_touches_inputs_in_the_expected_state() {
        let history = NotificationHistory::new();
        let a = input(&history, "a");
        let b = input(&history, "b");
        history.transition_inputs(a, InputState::Pending, InputState::Done);

        // `a` is Done, so moving Pending inputs through `b` leaves it alone.
        let changed = history.transition_inputs(b, InputState::Pending, InputState::Processing);

        assert_eq!(changed, 1);
        assert_eq!(
            states(&history),
            vec![Some(InputState::Done), Some(InputState::Processing)]
        );
    }

    #[test]
    fn a_failed_turn_returns_its_run_to_pending() {
        let history = NotificationHistory::new();
        let _a = input(&history, "a");
        let b = input(&history, "b");
        history.transition_inputs(b, InputState::Pending, InputState::Processing);
        history.transition_inputs(b, InputState::Processing, InputState::Pending);
        assert_eq!(
            states(&history),
            vec![Some(InputState::Pending), Some(InputState::Pending)]
        );
    }

    #[test]
    fn transition_survives_history_trimming() {
        let history = NotificationHistory::new();
        for i in 0..NOTIFICATION_HISTORY_LIMIT + 5 {
            input(&history, &i.to_string());
        }
        let last = NotificationId((NOTIFICATION_HISTORY_LIMIT + 5) as u64);
        let changed = history.transition_inputs(last, InputState::Pending, InputState::Done);
        assert_eq!(changed, NOTIFICATION_HISTORY_LIMIT);
    }

    #[test]
    fn transition_broadcasts_a_state_changed_event_per_changed_id() {
        let history = NotificationHistory::new();
        let (_, mut live) = history.subscribe(None);
        let a = input(&history, "a");
        let b = input(&history, "b");
        live.try_recv().unwrap(); // Added(a)
        live.try_recv().unwrap(); // Added(b)

        history.transition_inputs(b, InputState::Pending, InputState::Processing);

        assert_eq!(
            live.try_recv().unwrap(),
            HistoryEvent::StateChanged(a.0, InputState::Processing)
        );
        assert_eq!(
            live.try_recv().unwrap(),
            HistoryEvent::StateChanged(b.0, InputState::Processing)
        );
        assert!(live.try_recv().is_err());
    }

    #[test]
    fn truncate_from_drops_entries_at_or_after_the_cut_and_leaves_earlier_ones() {
        let history = NotificationHistory::new();
        let a = input(&history, "a");
        let b = input(&history, "b");
        let _c = input(&history, "c");

        let removed = history.truncate_from(b);

        assert_eq!(removed, 2);
        let backlog = history.subscribe(None).0;
        assert_eq!(backlog.len(), 1);
        assert_eq!(backlog[0].0, a.0);
    }

    #[test]
    fn clear_removes_the_transcript_without_reusing_notification_ids() {
        let history = NotificationHistory::new();
        let before = input(&history, "before");
        let mut live = history.subscribe(None).1;
        let _ = live.try_recv();

        let removed = history.clear();
        let after = input(&history, "after");

        assert_eq!(
            (removed, live.try_recv(), after),
            (1, Ok(HistoryEvent::Reset(1)), NotificationId(before.0 + 1))
        );
    }

    #[test]
    fn truncate_from_bumps_the_epoch_and_broadcasts_a_reset() {
        let history = NotificationHistory::new();
        let a = input(&history, "a");
        let (_, mut live) = history.subscribe(None);

        let removed = history.truncate_from(a);

        assert_eq!(removed, 1);
        assert_eq!(live.try_recv().unwrap(), HistoryEvent::Reset(1));
    }

    #[test]
    fn subscribe_from_resumes_within_the_same_epoch() {
        let history = NotificationHistory::new();
        let a = input(&history, "a");
        let b = input(&history, "b");

        let subscription = history.subscribe_from(Some((0, a.0)));

        assert!(!subscription.reset);
        assert_eq!(subscription.epoch, 0);
        assert_eq!(subscription.backlog.len(), 1);
        assert_eq!(subscription.backlog[0].0, b.0);
    }

    #[test]
    fn should_reset_when_a_reconnect_cursor_precedes_retained_history() {
        let history = NotificationHistory::new();
        let first = input(&history, "first");
        for _ in 0..=NOTIFICATION_HISTORY_LIMIT {
            input(&history, "later");
        }

        let subscription = history.subscribe_from(Some((0, first.0)));

        assert!(subscription.reset);
        assert_eq!(subscription.backlog.len(), NOTIFICATION_HISTORY_LIMIT);
        assert_eq!(subscription.backlog[0].0, first.0 + 2);
    }

    #[test]
    fn subscribe_from_resets_on_a_stale_epoch() {
        let history = NotificationHistory::new();
        let a = input(&history, "a");
        history.truncate_from(a);
        let b = input(&history, "b");

        // The caller's cursor is from epoch 0, which no longer exists.
        let subscription = history.subscribe_from(Some((0, a.0)));

        assert!(subscription.reset);
        assert_eq!(subscription.epoch, 1);
        assert_eq!(subscription.backlog.len(), 1);
        assert_eq!(subscription.backlog[0].0, b.0);
    }

    #[test]
    fn display_history_markdown_omits_automatic_text_by_default() {
        let history = NotificationHistory::new();
        history.push(
            DisplayMessage::new(
                DisplayMessageKind::User,
                "First paragraph.\n\nSecond paragraph.\n\nquestion\n\nContext line.",
            )
            .with_automatic_prefix_len("First paragraph.\n\nSecond paragraph.\n\n".len())
            .with_automatic_suffix_len("\n\nContext line.".len()),
        );

        assert_eq!(
            history.display_history_markdown(|_| true, false),
            "**You:**\n\nquestion"
        );
    }

    #[test]
    fn display_history_markdown_italicizes_automatic_text_when_included() {
        let history = NotificationHistory::new();
        history.push(
            DisplayMessage::new(
                DisplayMessageKind::User,
                "First paragraph.\n\nSecond paragraph.\n\nquestion\n\nContext line.",
            )
            .with_automatic_prefix_len("First paragraph.\n\nSecond paragraph.\n\n".len())
            .with_automatic_suffix_len("\n\nContext line.".len()),
        );

        assert_eq!(
            history.display_history_markdown(|_| true, true),
            "**You:**\n\n*First paragraph.*\n\n*Second paragraph.*\n\nquestion\n\n*Context line.*"
        );
    }

    #[test]
    fn automatic_prompt_cards_are_italicized_only_when_automatic_text_is_included() {
        let history = NotificationHistory::new();
        let message =
            DisplayMessage::automatic_prompt("No player message.\n\nPeriodic check-in prompt.");
        assert_eq!(message.kind(), DisplayMessageKind::Automatic);
        assert_eq!(message.explicit_text(), "");
        assert_eq!(
            message.automatic_prefix(),
            "No player message.\n\nPeriodic check-in prompt."
        );
        history.push(message);

        assert_eq!(
            history.display_history_markdown(|kind| kind == DisplayMessageKind::Automatic, false),
            ""
        );
        assert_eq!(
            history.display_history_markdown(|kind| kind == DisplayMessageKind::Automatic, true),
            "**Automatic prompt:**\n\n*No player message.*\n\n*Periodic check-in prompt.*"
        );
    }

    #[test]
    fn set_automatic_text_replaces_surrounding_text_and_broadcasts_the_update() {
        let history = NotificationHistory::new();
        let (_, mut live) = history.subscribe(None);
        let id = input(&history, "question");
        assert!(matches!(live.try_recv().unwrap(), HistoryEvent::Added(..)));

        assert!(history.set_automatic_text(id, "Player messages:\n\n", "\n\nContext"));
        let expected = DisplayMessage::new(
            DisplayMessageKind::User,
            "Player messages:\n\nquestion\n\nContext",
        )
        .with_input_state(InputState::Pending)
        .with_automatic_prefix_len("Player messages:\n\n".len())
        .with_automatic_suffix_len("\n\nContext".len());
        assert_eq!(
            live.try_recv().unwrap(),
            HistoryEvent::Updated(id.0, expected.clone())
        );
        assert_eq!(history.subscribe(None).0[0].1, expected);

        // Reapplying the same automatic text does not publish another update.
        assert!(history.set_automatic_text(id, "Player messages:\n\n", "\n\nContext"));
        assert!(live.try_recv().is_err());

        // Replacing it again keeps the original explicit text.
        assert!(history.set_automatic_text(id, "", ""));
        let message = &history.subscribe(None).0[0].1;
        assert_eq!(message.explicit_text(), "question");
        assert_eq!(message.automatic_prefix(), "");
        assert_eq!(message.automatic_suffix(), "");
        assert_eq!(
            live.try_recv().unwrap(),
            HistoryEvent::Updated(id.0, message.clone())
        );
    }

    #[test]
    fn subscribe_from_with_no_cursor_is_not_a_reset() {
        let history = NotificationHistory::new();
        let _a = input(&history, "a");

        let subscription = history.subscribe_from(None);

        assert!(!subscription.reset);
        assert_eq!(subscription.backlog.len(), 1);
    }
}
