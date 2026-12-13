use super::*;
use crate::ai::{build_prompt, history_exceeds_hard_limit, should_compact};
use crate::ai::{COMPACTION_KEEP_RECENT_MESSAGES, MAX_HISTORY_MESSAGES};
use crate::notes::{Note, NoteSource, Notes};
use genai::adapter::AdapterKind;

fn configuration() -> AiConfiguration {
    AiConfiguration {
        id: "test".to_owned(),
        name: "Test".to_owned(),
        interaction_method: AdapterKind::OpenAI,
        model_id: "model".to_owned(),
        url: "http://localhost/".to_owned(),
        persona_text: String::new(),
        context_window_tokens: crate::ai_config::DEFAULT_CONTEXT_WINDOW_TOKENS,
        max_output_tokens: crate::ai_config::DEFAULT_MAX_OUTPUT_TOKENS,
        reasoning_mode: crate::ai_config::ReasoningMode::Default,
    }
}

fn context(now: Instant) -> Context {
    Context {
        now,
        configuration: Ok(Some(configuration())),
        event_turns: true,
        periodic_turns: true,
        next_note_id: 1,
    }
}

fn clock(day: u32, paused: bool) -> ChatEvent {
    ChatEvent::GameClockObserved(GameClock {
        date: format!("250-01-{day:02}:100"),
        day: (250, 1, day),
        paused,
    })
}

#[test]
fn should_preserve_pending_inputs_and_other_data_when_clearing_history() {
    let now = Instant::now();
    let mut session = ChatSession::new(now);
    let ctx = context(now);
    session
        .notes
        .add(Note::new("n1".to_owned(), "keep".to_owned(), NoteSource::Player).unwrap())
        .unwrap();
    let turn = started_turn(&session.handle(&ctx, user("pending", 1))).unwrap();
    let effects = session.handle(&ctx, ChatEvent::BeginClear);
    assert!(turn.3.is_cancelled());
    assert_eq!(
        transitions(&effects),
        vec![(1, InputState::Processing, InputState::Pending)]
    );
    session.handle(
        &ctx,
        ChatEvent::FinishClear {
            target: Some(ClearTarget::History),
        },
    );
    assert_eq!(session.pending_user_message_count(), 1);
    assert_eq!(session.notes.find("n1").unwrap().text(), "keep");
    assert!(session.history.is_empty());
    assert!(started_turn(&session.handle(&ctx, ChatEvent::RestartPending)).is_some());
}

#[test]
fn should_keep_memory_unchanged_when_clear_fails() {
    let now = Instant::now();
    let ctx = context(now);
    let mut session = ChatSession::new(now);
    session
        .notes
        .add(Note::new("n1".to_owned(), "keep".to_owned(), NoteSource::Player).unwrap())
        .unwrap();
    session.handle(&ctx, ChatEvent::BeginClear);
    session.handle(&ctx, ChatEvent::FinishClear { target: None });
    assert_eq!(session.notes.find("n1").unwrap().text(), "keep");
    assert_eq!(session.chat_state(), ChatState::Blocked);
}

#[test]
fn should_preserve_history_and_ignore_cancelled_turn_when_clearing_notes() {
    let now = Instant::now();
    let ctx = context(now);
    let mut session = ChatSession::new(now);
    session.history = History::with_test_summary("preserved", &History::default());
    session
        .notes
        .add(Note::new("n1".to_owned(), "delete".to_owned(), NoteSource::Player).unwrap())
        .unwrap();
    let (id, prompt, history, _) = started_turn(&session.handle(&ctx, user("pending", 1))).unwrap();
    session.handle(&ctx, ChatEvent::BeginClear);
    session.handle(
        &ctx,
        ChatEvent::FinishClear {
            target: Some(ClearTarget::Notes),
        },
    );
    session.handle(&ctx, finished(id, answer(&history, &prompt, "stale")));
    assert_eq!(session.history.summary(), "preserved");
    assert!(session
        .notes
        .find(crate::notes::FORT_HISTORY_ID)
        .unwrap()
        .text()
        .is_empty());
    assert!(session.notes.find("n1").is_none());
    assert_eq!(session.pending_user_message_count(), 1);
}

fn context_with_large_input_budget(now: Instant) -> Context {
    let mut configuration = configuration();
    configuration.context_window_tokens = 2_000_000;
    Context {
        now,
        configuration: Ok(Some(configuration)),
        event_turns: true,
        periodic_turns: true,
        next_note_id: 1,
    }
}

fn report(text: &str) -> GameEvent {
    GameEvent {
        id: None,
        date: "250-01-01:0".to_owned(),
        report_type: None,
        category: "test".to_owned(),
        text: text.to_owned(),
    }
}

fn user(text: &str, id: u64) -> ChatEvent {
    ChatEvent::UserRequest {
        text: text.to_owned(),
        id: Some(NotificationId(id)),
    }
}

fn game_report(text: &str, id: u64) -> ChatEvent {
    ChatEvent::Report {
        event: report(text),
        id: Some(NotificationId(id)),
    }
}

fn knowledge_update(id: u64) -> ChatEvent {
    let article = crate::knowledge::Article {
        id: "new-reference".into(),
        title: "New reference".into(),
        sources: Vec::new(),
        keywords: Vec::new(),
        text: "Reference text".into(),
    };
    ChatEvent::KnowledgeUpdate {
        changes: crate::knowledge::KnowledgeChanges::between(&[], &[article]),
        id: Some(NotificationId(id)),
    }
}

#[test]
fn should_persist_acknowledged_knowledge_when_an_automatic_turn_is_suppressed() {
    let now = Instant::now();
    let ctx = context(now);
    let mut session = ChatSession::new(now);
    session.set_knowledge_versions(Default::default());
    session.handle(&ctx, knowledge_update(1));
    let (id, prompt, history, _) =
        started_turn(&session.handle(&ctx, ChatEvent::FlushDue)).unwrap();
    let effects = session.handle(&ctx, finished(id, answer(&history, &prompt, "NO_COMMENT")));
    let saved = effects
        .iter()
        .find_map(|effect| match effect {
            ChatEffect::PersistChatState(state) => state.knowledge_versions.as_ref(),
            _ => None,
        })
        .unwrap();
    assert!(saved.contains_key("new-reference"));
    assert!(session
        .knowledge_versions
        .as_deref()
        .unwrap()
        .contains_key("new-reference"));
}

#[test]
fn should_keep_knowledge_pending_when_a_turn_fails() {
    let now = Instant::now();
    let ctx = context(now);
    let mut session = ChatSession::new(now);
    session.set_knowledge_versions(Default::default());
    session.handle(&ctx, knowledge_update(1));
    let (id, _, _, _) = started_turn(&session.handle(&ctx, ChatEvent::FlushDue)).unwrap();
    session.handle(
        &ctx,
        finished(id, Err(TurnError::Failed("test failure".into()))),
    );
    assert!(session.knowledge_versions.as_deref().unwrap().is_empty());
    assert!(session.has_pending_knowledge_changes());
}

#[test]
fn should_acknowledge_only_versions_included_in_an_in_flight_turn() {
    let now = Instant::now();
    let ctx = context(now);
    let mut session = ChatSession::new(now);
    session.set_knowledge_versions(Default::default());
    session.handle(&ctx, knowledge_update(1));
    let (id, prompt, history, _) =
        started_turn(&session.handle(&ctx, ChatEvent::FlushDue)).unwrap();
    let mut updated = crate::knowledge::Article {
        id: "new-reference".into(),
        title: "New reference".into(),
        sources: Vec::new(),
        keywords: Vec::new(),
        text: "Reference text".into(),
    };
    let first = crate::knowledge::versions(std::slice::from_ref(&updated));
    updated.text = "Updated reference text".into();
    let second = crate::knowledge::versions(std::slice::from_ref(&updated));
    session.handle(
        &ctx,
        ChatEvent::KnowledgeUpdate {
            changes: crate::knowledge::KnowledgeChanges::from_versions(
                &first,
                &second,
                &[updated],
                2,
            ),
            id: Some(NotificationId(2)),
        },
    );
    let effects = session.handle(&ctx, finished(id, answer(&history, &prompt, "NO_COMMENT")));
    assert_eq!(session.knowledge_versions.as_deref(), Some(&first));
    let (next_id, next_prompt, next_history, _) = started_turn(&effects).unwrap();
    session.handle(
        &ctx,
        finished(next_id, answer(&next_history, &next_prompt, "NO_COMMENT")),
    );
    assert_eq!(session.knowledge_versions.as_deref(), Some(&second));
}

#[test]
fn should_share_the_knowledge_baseline_across_turns_without_updates() {
    let now = Instant::now();
    let ctx = context(now);
    let mut session = ChatSession::new(now);
    session.set_knowledge_versions(Default::default());
    for id in 1..=2 {
        let (turn_id, prompt, history, _) =
            started_turn(&session.handle(&ctx, user("hello", id))).unwrap();
        session.handle(&ctx, finished(turn_id, answer(&history, &prompt, "hello")));
    }
    let current = session.knowledge_versions.as_ref().unwrap();
    assert!(session
        .records
        .iter()
        .all(|record| Arc::ptr_eq(current, record.knowledge_before.as_ref().unwrap())));
}

#[test]
fn should_keep_the_previous_knowledge_baseline_when_an_update_is_acknowledged() {
    let now = Instant::now();
    let ctx = context(now);
    let mut session = ChatSession::new(now);
    session.set_knowledge_versions(Default::default());
    session.handle(&ctx, knowledge_update(1));
    let (id, prompt, history, _) =
        started_turn(&session.handle(&ctx, ChatEvent::FlushDue)).unwrap();
    session.handle(&ctx, finished(id, answer(&history, &prompt, "NO_COMMENT")));
    let previous = session.records[0].knowledge_before.as_ref().unwrap();
    let current = session.knowledge_versions.as_ref().unwrap();
    assert!(!Arc::ptr_eq(previous, current));
    assert!(previous.is_empty());
    assert!(current.contains_key("new-reference"));
}

#[test]
fn should_restore_knowledge_baseline_when_a_delivering_turn_is_rolled_back() {
    let now = Instant::now();
    let ctx = context(now);
    let mut session = ChatSession::new(now);
    session.set_knowledge_versions(Default::default());
    session.handle(&ctx, knowledge_update(1));
    let (id, prompt, history, _) =
        started_turn(&session.handle(&ctx, ChatEvent::FlushDue)).unwrap();
    session.handle(&ctx, finished(id, answer(&history, &prompt, "noted")));
    session.handle(
        &ctx,
        ChatEvent::Rollback {
            target: NotificationId(1),
            editor_text: String::new(),
        },
    );
    assert!(session.knowledge_versions.as_deref().unwrap().is_empty());
}

/// The turn an effect list starts, if it starts one.
fn started_turn(effects: &[ChatEffect]) -> Option<(u64, Prompt, History, CancellationToken)> {
    effects.iter().find_map(|effect| match effect {
        ChatEffect::StartTurn {
            turn_id,
            prompt,
            history,
            cancel,
            ..
        } => Some((*turn_id, prompt.clone(), history.clone(), cancel.clone())),
        _ => None,
    })
}

fn transitions(effects: &[ChatEffect]) -> Vec<(u64, InputState, InputState)> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            ChatEffect::TransitionInputs { through, from, to } => Some((through.0, *from, *to)),
            _ => None,
        })
        .collect()
}

fn published(effects: &[ChatEffect]) -> Vec<ChatState> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            ChatEffect::PublishChatState(state) => Some(*state),
            _ => None,
        })
        .collect()
}

fn notified(effects: &[ChatEffect], kind: DisplayMessageKind) -> Vec<String> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            ChatEffect::Notify(message) if message.kind == kind => Some(message.text.clone()),
            _ => None,
        })
        .collect()
}

fn persisted(effects: &[ChatEffect]) -> Vec<&History> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            ChatEffect::PersistChatState(state) => Some(&state.history),
            _ => None,
        })
        .collect()
}

fn answer(history: &History, prompt: &Prompt, text: &str) -> Result<TurnOutput, TurnError> {
    Ok(TurnOutput {
        history: crate::ai::history_after_turn(history, prompt, text),
        answer: text.to_owned(),
        exploration_limited: false,
        notes: None,
        announcement_progress: Vec::new(),
    })
}

fn finished(turn_id: u64, result: Result<TurnOutput, TurnError>) -> ChatEvent {
    ChatEvent::TurnFinished { turn_id, result }
}

#[test]
fn should_cancel_and_retry_pending_inputs_when_paused_and_resumed() {
    let now = Instant::now();
    let ctx = context(now);
    let mut session = ChatSession::new(now);
    let (id, prompt, history, cancel) =
        started_turn(&session.handle(&ctx, user("question", 1))).unwrap();

    let paused = session.handle(&ctx, ChatEvent::SetPaused(true));
    assert!(cancel.is_cancelled());
    assert_eq!(session.chat_state(), ChatState::Paused);
    assert_eq!(
        transitions(&paused),
        vec![(1, InputState::Processing, InputState::Pending)]
    );
    session.handle(&ctx, game_report("report", 2));
    assert!(session.flush_deadline().is_none());
    assert!(started_turn(&session.handle(&ctx, ChatEvent::FlushDue)).is_none());
    session.handle(&ctx, clock(1, false));
    assert!(started_turn(&session.handle(&ctx, clock(2, false))).is_none());
    session.handle(&ctx, finished(id, answer(&history, &prompt, "stale")));
    assert!(session.history().is_empty());

    let resumed = session.handle(&ctx, ChatEvent::SetPaused(false));
    let (id, prompt, history, _) =
        started_turn(&resumed).expect("pending user input should resume");
    let next = session.handle(&ctx, finished(id, answer(&history, &prompt, "done")));
    assert!(
        started_turn(&next).is_some(),
        "pending report should follow"
    );
}

#[test]
fn should_keep_pause_state_when_the_fortress_changes() {
    let now = Instant::now();
    let mut session = ChatSession::new(now);
    session.handle(&context(now), ChatEvent::SetPaused(true));
    session.reset_for_fortress(now);
    assert_eq!(session.chat_state(), ChatState::Paused);
    assert!(started_turn(&session.handle(&context(now), user("question", 1))).is_none());
}

#[test]
fn should_preserve_failure_block_when_pausing_and_resuming() {
    let now = Instant::now();
    let ctx = context(now);
    let mut session = ChatSession::new(now);
    let (id, _, _, _) = started_turn(&session.handle(&ctx, user("question", 1))).unwrap();
    session.handle(
        &ctx,
        finished(id, Err(TurnError::Failed("failure".to_owned()))),
    );
    session.handle(&ctx, ChatEvent::SetPaused(true));
    let resumed = session.handle(&ctx, ChatEvent::SetPaused(false));
    assert_eq!(session.chat_state(), ChatState::Blocked);
    assert!(started_turn(&resumed).is_none());
}

#[test]
fn should_warn_player_when_a_successful_answer_reached_an_exploration_budget() {
    let now = Instant::now();
    let ctx = context(now);
    let mut session = ChatSession::new(now);
    let (id, prompt, history, _) =
        started_turn(&session.handle(&ctx, user("investigate", 1))).unwrap();
    let mut result = answer(&history, &prompt, "Evidence so far.").unwrap();
    result.exploration_limited = true;
    let effects = session.handle(&ctx, finished(id, Ok(result)));
    assert!(notified(&effects, DisplayMessageKind::Warning)
        .iter()
        .any(|message| message.contains("may be incomplete")));
}

#[test]
fn a_user_request_starts_a_turn_right_away() {
    let now = Instant::now();
    let mut session = ChatSession::new(now);
    let effects = session.handle(&context(now), user("hello", 1));

    let (turn_id, prompt, _, _) = started_turn(&effects).expect("a turn starts");
    assert_eq!(turn_id, 0);
    assert_eq!(prompt.included_inputs, 1);
    assert_eq!(
        transitions(&effects),
        vec![(1, InputState::Pending, InputState::Processing)]
    );
    assert_eq!(published(&effects), vec![ChatState::Processing]);
    assert_eq!(session.chat_state(), ChatState::Processing);
}

#[test]
fn player_note_changes_persist_with_the_current_note_id_high_water_mark() {
    let now = Instant::now();
    let mut session = ChatSession::new(now);
    let mut context = context(now);
    context.next_note_id = 2;

    let effects = session.handle(
        &context,
        ChatEvent::RememberNote {
            id: "n1".to_owned(),
            text: "Finish the west wall.".to_owned(),
        },
    );

    assert_eq!(
        notified(&effects, DisplayMessageKind::Status),
        vec!["Saved note n1."]
    );
    let saved = effects.iter().find_map(|effect| match effect {
        ChatEffect::PersistChatState(state) => Some(state),
        _ => None,
    });
    let saved = saved.expect("the note is persisted");
    assert_eq!(saved.next_note_id, 2);
    assert_eq!(
        saved.notes.find("n1").map(Note::source),
        Some(NoteSource::Player)
    );
}

#[test]
fn rollback_restores_companion_notes_but_keeps_current_player_notes_and_id_state() {
    let now = Instant::now();
    let mut session = ChatSession::new(now);
    session.notes = Notes::from_records(vec![
        Note::new(
            "n1".to_owned(),
            "Companion note before the turn.".to_owned(),
            NoteSource::Companion,
        )
        .unwrap(),
        Note::new(
            "n2".to_owned(),
            "Player note before the turn.".to_owned(),
            NoteSource::Player,
        )
        .unwrap(),
    ])
    .unwrap();
    let mut context = context(now);
    context.next_note_id = 5;

    let started = session.handle(&context, user("Question", 1));
    let (turn_id, prompt, history, _) = started_turn(&started).unwrap();
    session.handle(
        &context,
        finished(turn_id, answer(&history, &prompt, "Answer")),
    );
    session.notes = Notes::from_records(vec![
        Note::new(
            "n1".to_owned(),
            "Player edit to companion note.".to_owned(),
            NoteSource::Companion,
        )
        .unwrap(),
        Note::new(
            "n2".to_owned(),
            "Updated player note.".to_owned(),
            NoteSource::Player,
        )
        .unwrap(),
        Note::new(
            "n3".to_owned(),
            "New player note.".to_owned(),
            NoteSource::Player,
        )
        .unwrap(),
        Note::new(
            "n4".to_owned(),
            "New companion note.".to_owned(),
            NoteSource::Companion,
        )
        .unwrap(),
    ])
    .unwrap();

    let effects = session.handle(
        &context,
        ChatEvent::Rollback {
            target: NotificationId(1),
            editor_text: String::new(),
        },
    );

    let notes = &session.notes;
    assert_eq!(
        notes
            .iter()
            .map(|note| (note.id(), note.text()))
            .collect::<Vec<_>>(),
        vec![
            ("n1", "Companion note before the turn."),
            ("n2", "Updated player note."),
            ("n3", "New player note.")
        ]
    );
    let saved = effects.iter().find_map(|effect| match effect {
        ChatEffect::PersistChatState(state) => Some(state),
        _ => None,
    });
    assert_eq!(saved.map(|state| state.next_note_id), Some(5));
}

#[test]
fn a_successful_turn_answers_commits_history_and_goes_idle() {
    let now = Instant::now();
    let mut session = ChatSession::new(now);
    let effects = session.handle(&context(now), user("hello", 1));
    let (turn_id, prompt, history, _) = started_turn(&effects).unwrap();

    let effects = session.handle(
        &context(now),
        finished(turn_id, answer(&history, &prompt, "hi")),
    );

    assert_eq!(
        notified(&effects, DisplayMessageKind::Companion),
        vec!["hi"]
    );
    assert_eq!(
        transitions(&effects),
        vec![(1, InputState::Processing, InputState::Done)]
    );
    assert_eq!(published(&effects), vec![ChatState::Idle]);
    assert_eq!(session.history().len(), 2);
    assert_eq!(persisted(&effects), vec![session.history()]);
    assert!(started_turn(&effects).is_none());
}

#[test]
fn input_arriving_during_a_turn_waits_and_then_gets_its_own_turn() {
    let now = Instant::now();
    let mut session = ChatSession::new(now);
    let effects = session.handle(&context(now), user("first", 1));
    let (turn_id, prompt, history, _) = started_turn(&effects).unwrap();

    let effects = session.handle(&context(now), user("second", 2));
    assert!(started_turn(&effects).is_none());
    assert!(published(&effects).is_empty());
    assert_eq!(session.pending_user_message_count(), 2);

    let effects = session.handle(
        &context(now),
        finished(turn_id, answer(&history, &prompt, "one")),
    );
    let (next_id, next_prompt, next_history, _) =
        started_turn(&effects).expect("the waiting input is sent next");
    assert_eq!(next_id, 1);
    assert_eq!(next_prompt.included_inputs, 1);
    assert_eq!(next_history.len(), 2);
    // No Idle state in between: processing continues.
    assert!(published(&effects).is_empty());
    // The finished turn's inputs are settled before the next turn takes its own.
    assert_eq!(
        transitions(&effects),
        vec![
            (1, InputState::Processing, InputState::Done),
            (2, InputState::Pending, InputState::Processing),
        ]
    );
}

#[test]
fn a_failed_turn_returns_its_inputs_to_pending_and_blocks() {
    let now = Instant::now();
    let mut session = ChatSession::new(now);
    let effects = session.handle(&context(now), user("hello", 1));
    let (turn_id, ..) = started_turn(&effects).unwrap();

    let effects = session.handle(
        &context(now),
        finished(turn_id, Err(TurnError::Failed("boom".to_owned()))),
    );

    assert_eq!(
        transitions(&effects),
        vec![(1, InputState::Processing, InputState::Pending)]
    );
    assert!(effects.iter().any(|e| matches!(
        e,
        ChatEffect::Block { reason } if reason.contains("AI request failed") && reason.contains("boom")
    )));
    assert_eq!(published(&effects), vec![ChatState::Blocked]);
    assert_eq!(session.pending_user_message_count(), 1);
    assert_eq!(session.history().len(), 0);
    assert!(persisted(&effects).is_empty());
}

#[test]
fn nothing_starts_while_blocked_until_resumed() {
    let now = Instant::now();
    let mut session = ChatSession::new(now);
    let effects = session.handle(&context(now), user("hello", 1));
    let (turn_id, ..) = started_turn(&effects).unwrap();
    session.handle(
        &context(now),
        finished(turn_id, Err(TurnError::Failed("boom".to_owned()))),
    );

    let effects = session.handle(&context(now), user("again", 2));
    assert!(started_turn(&effects).is_none());
    assert_eq!(session.chat_state(), ChatState::Blocked);

    let effects = session.handle(&context(now), ChatEvent::Resume);
    assert_eq!(published(&effects), vec![ChatState::Idle]);
    // Resuming alone sends nothing; the next input does, and it carries every
    // request retained during the block.
    assert!(started_turn(&effects).is_none());

    let effects = session.handle(&context(now), user("third", 3));
    let (_, prompt, ..) = started_turn(&effects).expect("the next input sends the queue");
    assert_eq!(prompt.included_inputs, 3);
}

#[test]
fn a_request_without_a_configuration_blocks_and_keeps_the_input() {
    let now = Instant::now();
    let mut session = ChatSession::new(now);
    let mut context = context(now);
    context.configuration = Ok(None);

    let effects = session.handle(&context, user("hello", 1));

    assert!(started_turn(&effects).is_none());
    assert!(effects.iter().any(|e| matches!(
        e,
        ChatEffect::Block { reason } if reason == "No active AI configuration."
    )));
    assert!(transitions(&effects).is_empty());
    assert_eq!(session.chat_state(), ChatState::Blocked);
}

#[test]
fn a_configuration_error_blocks_with_the_error() {
    let now = Instant::now();
    let mut session = ChatSession::new(now);
    let mut context = context(now);
    context.configuration = Err("cannot read configuration".to_owned());

    let effects = session.handle(&context, user("hello", 1));

    assert!(effects.iter().any(|e| matches!(
        e,
        ChatEffect::Block { reason } if reason.contains("cannot read configuration")
    )));
}

#[test]
fn cancelling_returns_the_inputs_to_pending_without_blocking() {
    let now = Instant::now();
    let mut session = ChatSession::new(now);
    let effects = session.handle(&context(now), user("hello", 1));
    let (turn_id, _, _, cancel) = started_turn(&effects).unwrap();

    let effects = session.handle(&context(now), ChatEvent::CancelTurn);
    assert!(cancel.is_cancelled());
    // The turn is still in flight until it reports back.
    assert!(effects.is_empty());
    assert_eq!(session.chat_state(), ChatState::Processing);

    let effects = session.handle(&context(now), finished(turn_id, Err(TurnError::Cancelled)));
    assert_eq!(
        transitions(&effects),
        vec![(1, InputState::Processing, InputState::Pending)]
    );
    assert_eq!(published(&effects), vec![ChatState::Idle]);
    assert_eq!(session.pending_user_message_count(), 1);
}

#[test]
fn cancelling_an_unnotified_turn_discards_its_hidden_input() {
    let now = Instant::now();
    let mut session = ChatSession::new(now);
    let effects = session.handle(
        &context(now),
        ChatEvent::StartupOrientation {
            text: "[Automatic session start]".to_owned(),
        },
    );
    let (turn_id, _, _, cancel) = started_turn(&effects).unwrap();

    session.handle(&context(now), ChatEvent::CancelUnnotifiedTurn);
    assert!(cancel.is_cancelled());
    session.handle(&context(now), finished(turn_id, Err(TurnError::Cancelled)));

    assert_eq!(session.pending_user_message_count(), 0);
    assert_eq!(session.chat_state(), ChatState::Idle);
}

#[test]
fn should_discard_deferred_orientation_without_losing_visible_inputs_when_unloaded() {
    let now = Instant::now();
    let ctx = context(now);
    let mut session = ChatSession::new(now);
    session.handle(&ctx, ChatEvent::SetPaused(true));
    session.handle(
        &ctx,
        ChatEvent::StartupOrientation {
            text: "[Automatic session start]".to_owned(),
        },
    );
    session.handle(&ctx, user("Keep this", 1));
    session.handle(&ctx, game_report("Keep this report", 2));
    session.handle(&ctx, ChatEvent::CancelUnnotifiedTurn);
    assert_eq!(session.pending_user_message_count(), 1);
    assert_eq!(session.pending_report_count(), 1);
    let (_, prompt, _, _) = started_turn(&session.handle(&ctx, ChatEvent::SetPaused(false)))
        .expect("visible input remains pending");
    assert_eq!(prompt.through, Some(NotificationId(1)));
}

#[test]
fn should_preserve_an_in_flight_user_request_when_discarding_queued_orientation() {
    let now = Instant::now();
    let ctx = context(now);
    let mut session = ChatSession::new(now);
    let (id, prompt, history, cancel) =
        started_turn(&session.handle(&ctx, user("first", 1))).unwrap();
    session.handle(
        &ctx,
        ChatEvent::StartupOrientation {
            text: "[Automatic session start]".to_owned(),
        },
    );
    session.handle(&ctx, game_report("report", 2));
    session.handle(&ctx, ChatEvent::CancelUnnotifiedTurn);
    assert!(!cancel.is_cancelled());
    let effects = session.handle(&ctx, finished(id, answer(&history, &prompt, "done")));
    let (_, next, _, _) = started_turn(&effects).expect("report remains pending");
    assert_eq!(next.through, Some(NotificationId(2)));
}

#[test]
fn a_report_from_a_turn_that_is_not_in_flight_is_ignored() {
    let now = Instant::now();
    let mut session = ChatSession::new(now);
    let effects = session.handle(&context(now), user("hello", 1));
    let (turn_id, prompt, history, _) = started_turn(&effects).unwrap();

    let stale = session.handle(
        &context(now),
        finished(turn_id + 7, answer(&history, &prompt, "late")),
    );
    assert!(stale.is_empty());
    assert_eq!(session.chat_state(), ChatState::Processing);
    assert_eq!(session.history().len(), 0);

    // The real report still works, once; a repeat is stale.
    let done = session.handle(
        &context(now),
        finished(turn_id, answer(&history, &prompt, "hi")),
    );
    assert_eq!(notified(&done, DisplayMessageKind::Companion), vec!["hi"]);
    let repeat = session.handle(
        &context(now),
        finished(turn_id, answer(&history, &prompt, "hi again")),
    );
    assert!(repeat.is_empty());
    assert_eq!(session.history().len(), 2);
}

#[test]
fn resetting_for_a_new_fortress_cancels_old_work_and_starts_new_operation_ids() {
    let now = Instant::now();
    let mut session = ChatSession::new(now);
    let (old_turn_id, old_prompt, old_history, old_cancel) =
        started_turn(&session.handle(&context(now), user("old", 1))).unwrap();

    session.reset_for_fortress(now + Duration::from_secs(1));
    let stale_effects = session.handle(
        &context(now + Duration::from_secs(1)),
        finished(old_turn_id, answer(&old_history, &old_prompt, "stale")),
    );
    let (new_turn_id, _, _, _) =
        started_turn(&session.handle(&context(now + Duration::from_secs(1)), user("new", 2)))
            .unwrap();

    assert_eq!(
        (
            old_cancel.is_cancelled(),
            stale_effects.is_empty(),
            new_turn_id,
            session.pending_user_message_count(),
        ),
        (true, true, old_turn_id + 1, 1)
    );
}

#[test]
fn reports_wait_for_the_flush_timer_and_are_sent_together() {
    let now = Instant::now();
    let mut session = ChatSession::new(now);
    assert_eq!(session.flush_deadline(), None);

    let effects = session.handle(&context(now), game_report("one", 1));
    // The first queued input moves the rollback floor from none to itself.
    assert_eq!(published_floors(&effects), vec![Some(NotificationId(1))]);
    assert_eq!(session.flush_deadline(), Some(now + EVENT_FLUSH_DELAY));
    // The deadline belongs to the first report; later ones do not postpone it.
    let later = now + Duration::from_secs(2);
    session.handle(&context(later), game_report("two", 2));
    assert_eq!(session.flush_deadline(), Some(now + EVENT_FLUSH_DELAY));

    let due = now + EVENT_FLUSH_DELAY;
    let effects = session.handle(&context(due), ChatEvent::FlushDue);
    let (_, prompt, ..) = started_turn(&effects).expect("the flush starts a turn");
    assert_eq!(prompt.included_inputs, 2);
    assert_eq!(session.flush_deadline(), None);
    assert_eq!(session.check_deadline(), due + PERIODIC_CHECK_INTERVAL);
}

fn capture_dispatch_trace(run: impl FnOnce()) -> String {
    use std::io::Write;
    use std::sync::Mutex;

    struct Writer(Arc<Mutex<Vec<u8>>>);
    impl Write for Writer {
        fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().write(data)
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    let output = Arc::new(Mutex::new(Vec::new()));
    let writer_output = output.clone();
    let subscriber = tracing_subscriber::fmt()
        .without_time()
        .with_ansi(false)
        .with_max_level(tracing::Level::DEBUG)
        .with_writer(move || Writer(writer_output.clone()))
        .finish();
    tracing::subscriber::with_default(subscriber, run);
    let bytes = output.lock().unwrap().clone();
    String::from_utf8(bytes).unwrap()
}

#[test]
fn should_trace_flush_gates_without_report_or_configuration_contents() {
    let trace = capture_dispatch_trace(|| {
        let now = Instant::now();
        let mut session = ChatSession::new(now);
        let mut ctx = context(now);
        ctx.event_turns = false;
        ctx.configuration
            .as_mut()
            .unwrap()
            .as_mut()
            .unwrap()
            .persona_text = "private configuration".to_owned();
        session.handle(&ctx, game_report("private report", 1));
        ctx.now += EVENT_FLUSH_DELAY;
        session.handle(&ctx, ChatEvent::FlushDue);
        session.handle(&ctx, ChatEvent::CheckDue);
    });

    assert!(trace.contains("Scheduled report flush"));
    assert!(trace.contains("Cleared report flush"));
    assert!(trace.contains("reason=\"flush_due\""));
    assert!(trace.contains("flush_deadline=\"due\""));
    assert!(trace.contains("flush_deadline=\"absent\""));
    assert!(trace.contains("event_turns=false"));
    assert!(trace.contains("pending_reports=1"));
    assert!(!trace.contains("private report"));
    assert!(!trace.contains("private configuration"));
}

#[test]
fn should_trace_future_deadlines_only_when_reports_are_pending() {
    let trace = capture_dispatch_trace(|| {
        let now = Instant::now();
        let mut session = ChatSession::new(now);
        session.handle(&context(now), ChatEvent::CheckDue);
        session.handle(&context(now), game_report("report", 1));
        session.handle(&context(now + Duration::from_secs(1)), ChatEvent::CheckDue);
    });

    assert_eq!(trace.matches("Pending report dispatch state").count(), 1);
    assert!(trace.contains("flush_deadline=\"future\""));
}

#[test]
fn should_trace_when_an_in_flight_turn_prevents_report_dispatch() {
    let trace = capture_dispatch_trace(|| {
        let now = Instant::now();
        let mut session = ChatSession::new(now);
        session.handle(&context(now), user("question", 1));
        session.handle(&context(now), game_report("report", 2));
        session.handle(&context(now + EVENT_FLUSH_DELAY), ChatEvent::FlushDue);
    });

    assert!(trace.contains("Report turn could not start"));
    assert!(trace.contains("turn_in_flight=true"));
}

#[test]
fn flushing_does_nothing_when_event_turns_are_off() {
    let now = Instant::now();
    let mut session = ChatSession::new(now);
    session.handle(&context(now), game_report("one", 1));

    let mut off = context(now);
    off.event_turns = false;
    let effects = session.handle(&off, ChatEvent::FlushDue);

    assert!(started_turn(&effects).is_none());
    // The report stays queued for the next turn.
    assert_eq!(session.pending_report_count(), 1);
    assert_eq!(session.flush_deadline(), None);
}

#[test]
fn should_queue_knowledge_update_like_a_report_when_event_turns_are_off() {
    let now = Instant::now();
    let mut session = ChatSession::new(now);
    let mut off = context(now);
    off.event_turns = false;
    session.handle(&off, knowledge_update(1));
    assert!(started_turn(&session.handle(&off, ChatEvent::FlushDue)).is_none());
    assert_eq!(session.pending_report_count(), 1);
    let (_, prompt, ..) = started_turn(&session.handle(&off, user("question", 2))).unwrap();
    assert_eq!(prompt.kind, crate::ai::PromptKind::Automated);
    assert_eq!(prompt.included_inputs, 1);
    assert_eq!(prompt.through, Some(NotificationId(1)));
}

#[test]
fn should_keep_pending_knowledge_changes_available_during_an_in_flight_turn() {
    let now = Instant::now();
    let mut session = ChatSession::new(now);
    session.handle(&context(now), knowledge_update(1));
    session.handle(&context(now), ChatEvent::FlushDue);
    assert!(session
        .pending_knowledge_changes()
        .articles
        .contains_key("new-reference"));
}

#[test]
fn flushing_does_nothing_while_blocked() {
    let now = Instant::now();
    let mut session = ChatSession::new(now);
    let mut none = context(now);
    none.configuration = Ok(None);
    session.handle(&none, user("hello", 1)); // Blocks: no configuration.
    session.handle(&context(now), game_report("one", 2));

    let effects = session.handle(&context(now), ChatEvent::FlushDue);

    assert!(started_turn(&effects).is_none());
    assert_eq!(session.pending_report_count(), 1);
}

#[test]
fn a_user_request_cancels_the_pending_flush() {
    let now = Instant::now();
    let mut session = ChatSession::new(now);
    session.handle(&context(now), game_report("one", 1));
    assert!(session.flush_deadline().is_some());

    let effects = session.handle(&context(now), user("question", 2));

    assert_eq!(session.flush_deadline(), None);
    // The queue starts with a report, so the first turn is an automated one
    // for the report alone; the request follows.
    let (_, prompt, ..) = started_turn(&effects).unwrap();
    assert_eq!(prompt.kind, crate::ai::PromptKind::Automated);
    assert_eq!(prompt.included_inputs, 1);
}

#[test]
fn should_start_daily_check_in_without_reports_when_game_day_advances() {
    let now = Instant::now();
    let mut session = ChatSession::new(now);
    let ctx = context(now);
    assert!(started_turn(&session.handle(&ctx, clock(1, false))).is_none());
    assert!(started_turn(&session.handle(&ctx, clock(1, false))).is_none());
    let effects = session.handle(&ctx, clock(2, false));
    let (_, prompt, ..) = started_turn(&effects).expect("a running game gets a check");
    assert_eq!(prompt.kind.telemetry_source(), "periodic_check");
    assert!(!prompt.kind.is_user_interaction());
    assert_eq!(prompt.included_inputs, 1);
}

#[test]
fn should_not_check_in_when_disabled_or_game_is_paused() {
    let now = Instant::now();
    let mut session = ChatSession::new(now);
    let mut off = context(now);
    off.periodic_turns = false;
    assert!(started_turn(&session.handle(&off, clock(1, false))).is_none());
    assert!(started_turn(&session.handle(&off, clock(2, false))).is_none());
    let ctx = context(now);
    assert!(started_turn(&session.handle(&ctx, clock(2, true))).is_none());
    assert!(started_turn(&session.handle(&ctx, clock(3, true))).is_none());
    assert!(started_turn(&session.handle(&ctx, clock(3, false))).is_some());
}

#[test]
fn should_coalesce_missed_days_while_another_turn_is_in_flight() {
    let now = Instant::now();
    let ctx = context(now);
    let mut session = ChatSession::new(now);
    session.handle(&ctx, clock(1, false));
    let (id, prompt, history, _) =
        started_turn(&session.handle(&ctx, user("question", 1))).unwrap();
    session.handle(&ctx, clock(2, false));
    session.handle(&ctx, clock(3, false));
    assert!(
        matches!(session.queue.back(), Some(AiInput::PeriodicCheck { game_date }) if game_date == "250-01-03:100")
    );
    let effects = session.handle(&ctx, finished(id, answer(&history, &prompt, "done")));
    let (_, prompt, _, _) = started_turn(&effects).unwrap();
    assert_eq!(prompt.kind, crate::ai::PromptKind::PeriodicCheck);
    assert_eq!(prompt.included_inputs, 1);
}

#[test]
fn should_establish_a_fresh_baseline_when_check_ins_are_reenabled() {
    let now = Instant::now();
    let mut ctx = context(now);
    let mut session = ChatSession::new(now);
    session.handle(&ctx, ChatEvent::AutomaticTurnsChanged);
    session.handle(&ctx, clock(1, false));
    session.handle(&ctx, ChatEvent::SetPaused(true));
    session.handle(&ctx, clock(2, false));
    ctx.periodic_turns = false;
    session.handle(&ctx, ChatEvent::AutomaticTurnsChanged);
    assert!(session.queue.is_empty());
    ctx.periodic_turns = true;
    session.handle(&ctx, ChatEvent::AutomaticTurnsChanged);
    session.handle(&ctx, ChatEvent::SetPaused(false));
    assert!(started_turn(&session.handle(&ctx, clock(4, false))).is_none());
    assert!(started_turn(&session.handle(&ctx, clock(5, false))).is_some());
}

#[test]
fn should_reset_the_baseline_when_game_time_moves_backwards() {
    let now = Instant::now();
    let ctx = context(now);
    let mut session = ChatSession::new(now);
    session.handle(&ctx, clock(5, false));
    assert!(started_turn(&session.handle(&ctx, clock(3, false))).is_none());
    assert!(started_turn(&session.handle(&ctx, clock(4, false))).is_some());
}

#[test]
fn should_establish_a_fresh_baseline_after_a_fortress_change() {
    let now = Instant::now();
    let ctx = context(now);
    let mut session = ChatSession::new(now);
    session.handle(&ctx, clock(1, false));
    session.reset_for_fortress(now);
    assert!(started_turn(&session.handle(&ctx, clock(5, false))).is_none());
    assert!(started_turn(&session.handle(&ctx, clock(6, false))).is_some());
}

#[test]
fn should_suppress_no_comment_from_a_daily_check_in() {
    let now = Instant::now();
    let ctx = context(now);
    let mut session = ChatSession::new(now);
    session.handle(&ctx, clock(1, false));
    let (id, prompt, history, _) = started_turn(&session.handle(&ctx, clock(2, false))).unwrap();
    let effects = session.handle(&ctx, finished(id, answer(&history, &prompt, "NO_COMMENT")));
    assert!(notified(&effects, DisplayMessageKind::Companion).is_empty());
    assert!(session.history().is_empty());
}

#[test]
fn should_coalesce_a_failed_in_flight_check_in_with_a_newer_pending_one() {
    let now = Instant::now();
    let ctx = context(now);
    let mut session = ChatSession::new(now);
    session.handle(&ctx, clock(1, false));
    let (id, _, _, _) = started_turn(&session.handle(&ctx, clock(2, false))).unwrap();
    session.handle(&ctx, clock(3, false));
    session.handle(&ctx, finished(id, Err(TurnError::Failed("test".into()))));
    assert_eq!(session.queue.len(), 1);
    assert!(
        matches!(session.queue.front(), Some(AiInput::PeriodicCheck { game_date }) if game_date == "250-01-03:100")
    );
}

#[test]
fn should_discard_disabled_in_flight_check_in_if_it_fails_after_reenabling() {
    let now = Instant::now();
    let mut ctx = context(now);
    let mut session = ChatSession::new(now);
    session.handle(&ctx, ChatEvent::AutomaticTurnsChanged);
    session.handle(&ctx, clock(1, false));
    let (id, _, _, _) = started_turn(&session.handle(&ctx, clock(2, false))).unwrap();
    ctx.periodic_turns = false;
    session.handle(&ctx, ChatEvent::AutomaticTurnsChanged);
    ctx.periodic_turns = true;
    session.handle(&ctx, ChatEvent::AutomaticTurnsChanged);
    session.handle(&ctx, finished(id, Err(TurnError::Failed("test".into()))));
    assert!(session.queue.is_empty());
}

#[test]
fn should_not_start_a_check_in_without_a_configuration() {
    let now = Instant::now();
    let mut ctx = context(now);
    ctx.configuration = Ok(None);
    let mut session = ChatSession::new(now);
    session.handle(&ctx, clock(1, false));
    assert!(started_turn(&session.handle(&ctx, clock(2, false))).is_none());
    assert_eq!(session.chat_state(), ChatState::Idle);
}

#[test]
fn a_no_comment_answer_to_an_automatic_turn_is_neither_shown_nor_remembered() {
    let now = Instant::now();
    let mut session = ChatSession::new(now);
    session.handle(&context(now), game_report("one", 1));
    let effects = session.handle(&context(now), ChatEvent::FlushDue);
    let (turn_id, prompt, history, _) = started_turn(&effects).unwrap();

    let effects = session.handle(
        &context(now),
        finished(turn_id, answer(&history, &prompt, "NO_COMMENT")),
    );

    assert!(notified(&effects, DisplayMessageKind::Companion).is_empty());
    assert_eq!(
        transitions(&effects),
        vec![(1, InputState::Processing, InputState::Done)]
    );
    assert_eq!(session.history().len(), 0);
}

#[test]
fn should_persist_note_changes_when_an_automatic_turn_returns_no_comment() {
    use std::sync::{atomic::AtomicU64, Arc};
    let now = Instant::now();
    let mut session = ChatSession::new(now);
    session.handle(&context(now), game_report("one", 1));
    let effects = session.handle(&context(now), ChatEvent::FlushDue);
    let (turn_id, prompt, history, _) = started_turn(&effects).unwrap();
    let mut workspace =
        crate::notes::NoteWorkspace::new(Notes::default(), Arc::new(AtomicU64::new(1)));
    workspace.create("Remember this".to_owned()).unwrap();
    let mut output = answer(&history, &prompt, "NO_COMMENT").unwrap();
    output.notes = Some(workspace);
    let mut finish_context = context(now);
    finish_context.next_note_id = 2;

    let effects = session.handle(&finish_context, finished(turn_id, Ok(output)));

    assert!(effects.iter().any(|effect| matches!(effect, ChatEffect::PersistChatState(state) if state.notes.find("n1").is_some())));
}

#[test]
fn should_discard_note_changes_when_a_cancelled_turn_returns_success() {
    use std::sync::{atomic::AtomicU64, Arc};
    let now = Instant::now();
    let mut session = ChatSession::new(now);
    let effects = session.handle(&context(now), user("hello", 1));
    let (turn_id, prompt, history, _) = started_turn(&effects).unwrap();
    let mut workspace =
        crate::notes::NoteWorkspace::new(Notes::default(), Arc::new(AtomicU64::new(1)));
    workspace.create("discard".to_owned()).unwrap();
    let mut output = answer(&history, &prompt, "done").unwrap();
    output.notes = Some(workspace);
    session.handle(&context(now), ChatEvent::CancelTurn);
    let mut finish_context = context(now);
    finish_context.next_note_id = 2;

    session.handle(&finish_context, finished(turn_id, Ok(output)));

    assert!(session.notes().find("n1").is_none());
}

#[test]
fn should_restore_history_without_migrating_diaries_and_persist_player_clearing() {
    let now = Instant::now();
    let mut session = ChatSession::new(now);
    let legacy = Notes::from_records(vec![Note::new(
        "n5".to_owned(),
        "old diary".to_owned(),
        NoteSource::Companion,
    )
    .unwrap()])
    .unwrap();
    session
        .restore_chat_state(
            History::default(),
            legacy,
            "250-01-01:0".to_owned(),
            "250-01-02:0".to_owned(),
        )
        .unwrap();
    assert_eq!(session.notes().find("n5").unwrap().text(), "old diary");
    assert!(session
        .notes()
        .find(crate::notes::FORT_HISTORY_ID)
        .unwrap()
        .text()
        .is_empty());
    let mut workspace = crate::notes::NoteWorkspace::new(
        session.notes().clone(),
        std::sync::Arc::new(std::sync::atomic::AtomicU64::new(6)),
    );
    workspace
        .append(crate::notes::FORT_HISTORY_ID, "new history".to_owned())
        .unwrap();
    session.notes = workspace.commit(session.notes()).unwrap();
    let mut ctx = context(now);
    ctx.next_note_id = 6;
    let effects = session.handle(
        &ctx,
        ChatEvent::ForgetNote {
            id: crate::notes::FORT_HISTORY_ID.to_owned(),
        },
    );
    assert!(session
        .notes()
        .find(crate::notes::FORT_HISTORY_ID)
        .unwrap()
        .append_only());
    assert!(effects.iter().any(|effect| matches!(effect, ChatEffect::PersistChatState(state) if state.notes.find(crate::notes::FORT_HISTORY_ID).unwrap().text().is_empty())));
}

#[test]
fn should_persist_history_appends_and_remove_them_on_turn_rollback() {
    let now = Instant::now();
    let mut session = ChatSession::new(now);
    let effects = session.handle(&context(now), user("hello", 1));
    let (turn_id, prompt, history, _) = started_turn(&effects).unwrap();
    let mut workspace = crate::notes::NoteWorkspace::new(
        session.notes().clone(),
        std::sync::Arc::new(std::sync::atomic::AtomicU64::new(1)),
    );
    workspace
        .append(crate::notes::FORT_HISTORY_ID, "entry".to_owned())
        .unwrap();
    let mut output = answer(&history, &prompt, "done").unwrap();
    output.notes = Some(workspace);
    let effects = session.handle(&context(now), finished(turn_id, Ok(output)));
    assert!(effects.iter().any(|effect| matches!(effect, ChatEffect::PersistChatState(state) if state.notes.find(crate::notes::FORT_HISTORY_ID).unwrap().text() == "entry")));
    session.handle(&context(now), rollback(1, ""));
    assert!(session
        .notes()
        .find(crate::notes::FORT_HISTORY_ID)
        .unwrap()
        .text()
        .is_empty());
}

#[test]
fn should_preserve_pending_input_when_concurrent_notes_prevent_commit() {
    use std::sync::{atomic::AtomicU64, Arc};
    let now = Instant::now();
    let mut session = ChatSession::new(now);
    let effects = session.handle(&context(now), user("hello", 1));
    let (turn_id, prompt, history, _) = started_turn(&effects).unwrap();
    let mut workspace =
        crate::notes::NoteWorkspace::new(Notes::default(), Arc::new(AtomicU64::new(1)));
    workspace.create("staged".to_owned()).unwrap();
    session.notes = Notes::from_records(
        (2..=201)
            .map(|id| Note::new(format!("n{id}"), "player".to_owned(), NoteSource::Player).unwrap())
            .collect(),
    )
    .unwrap();
    let mut output = answer(&history, &prompt, "done").unwrap();
    output.notes = Some(workspace);
    let mut finish_context = context(now);
    finish_context.next_note_id = 202;

    session.handle(&finish_context, finished(turn_id, Ok(output)));

    assert_eq!(session.pending_user_message_count(), 1);
    assert_eq!(session.history().len(), 0);
    assert!(session.notes().find("n1").is_none());
}

#[test]
fn should_restore_companion_notes_but_keep_player_notes_when_a_turn_is_rolled_back() {
    use std::sync::{atomic::AtomicU64, Arc};
    let now = Instant::now();
    let mut session = ChatSession::new(now);
    let effects = session.handle(&context(now), user("hello", 1));
    let (turn_id, prompt, history, _) = started_turn(&effects).unwrap();
    let allocator = Arc::new(AtomicU64::new(1));
    let mut workspace = crate::notes::NoteWorkspace::new(Notes::default(), allocator);
    workspace.create("companion".to_owned()).unwrap();
    let mut player_context = context(now);
    player_context.next_note_id = 3;
    session.handle(
        &player_context,
        ChatEvent::RememberNote {
            id: "n2".to_owned(),
            text: "player".to_owned(),
        },
    );
    let mut output = answer(&history, &prompt, "done").unwrap();
    output.notes = Some(workspace);
    session.handle(&player_context, finished(turn_id, Ok(output)));

    session.handle(&player_context, rollback(1, ""));

    assert!(session.notes().find("n1").is_none());
    assert!(session.notes().find("n2").is_some());
}

#[test]
fn an_automatic_answer_is_shown_with_a_beep_and_remembered() {
    let now = Instant::now();
    let mut session = ChatSession::new(now);
    session.handle(&context(now), game_report("one", 1));
    let effects = session.handle(&context(now), ChatEvent::FlushDue);
    let (turn_id, prompt, history, _) = started_turn(&effects).unwrap();

    let effects = session.handle(
        &context(now),
        finished(turn_id, answer(&history, &prompt, "A dwarf is in danger.")),
    );

    let beeps: Vec<bool> = effects
        .iter()
        .filter_map(|e| match e {
            ChatEffect::Notify(m) if m.kind == DisplayMessageKind::Companion => Some(m.beep),
            _ => None,
        })
        .collect();
    assert_eq!(beeps, vec![true]);
    assert_eq!(session.history().len(), 2);
}

#[test]
fn only_changes_of_chat_state_are_published() {
    let now = Instant::now();
    let mut session = ChatSession::new(now);
    // Still idle: nothing to publish.
    assert!(published(&session.handle(&context(now), game_report("one", 1))).is_empty());
    assert!(published(&session.handle(&context(now), ChatEvent::Resume)).is_empty());
}

fn published_floors(effects: &[ChatEffect]) -> Vec<Option<NotificationId>> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            ChatEffect::PublishRollbackFloor(floor) => Some(*floor),
            _ => None,
        })
        .collect()
}

#[test]
fn the_rollback_floor_is_none_until_something_is_queued() {
    let now = Instant::now();
    let session = ChatSession::new(now);
    assert_eq!(session.rollback_floor(), None);
}

#[test]
fn the_rollback_floor_is_the_oldest_queued_input() {
    let now = Instant::now();
    let mut session = ChatSession::new(now);
    let mut context = context(now);
    // No configuration, so inputs stay queued instead of starting a turn.
    context.configuration = Ok(None);

    let effects = session.handle(&context, user("first", 1));
    assert_eq!(session.rollback_floor(), Some(NotificationId(1)));
    assert_eq!(published_floors(&effects), vec![Some(NotificationId(1))]);

    // A second, newer input does not move the floor.
    let effects = session.handle(&context, user("second", 2));
    assert_eq!(session.rollback_floor(), Some(NotificationId(1)));
    assert!(published_floors(&effects).is_empty());
}

#[test]
fn the_rollback_floor_moves_to_processing_inputs_while_a_turn_is_in_flight() {
    let now = Instant::now();
    let mut session = ChatSession::new(now);
    let effects = session.handle(&context(now), user("hello", 1));
    // The input is now Processing, not Pending, but it is still queued and
    // still the floor: it has not been committed to history yet. It was
    // already published as the floor the moment it was queued, in this same
    // step, so starting the turn does not publish it again.
    assert_eq!(session.rollback_floor(), Some(NotificationId(1)));
    assert_eq!(published_floors(&effects), vec![Some(NotificationId(1))]);
}

#[test]
fn the_rollback_floor_stays_on_a_committed_turns_inputs() {
    let now = Instant::now();
    let mut session = ChatSession::new(now);
    let effects = session.handle(&context(now), user("hello", 1));
    let (turn_id, prompt, history, _) = started_turn(&effects).unwrap();

    let effects = session.handle(
        &context(now),
        finished(turn_id, answer(&history, &prompt, "hi")),
    );

    // The turn is now a checkpoint, so its input is still eligible.
    assert_eq!(session.rollback_floor(), Some(NotificationId(1)));
    // The floor did not change, so it is not published again.
    assert!(published_floors(&effects).is_empty());
}

#[test]
fn the_rollback_floor_returns_to_a_failed_turns_inputs() {
    let now = Instant::now();
    let mut session = ChatSession::new(now);
    let effects = session.handle(&context(now), user("hello", 1));
    let (turn_id, ..) = started_turn(&effects).unwrap();
    // Already the floor while in flight: failure does not move it.
    assert_eq!(session.rollback_floor(), Some(NotificationId(1)));

    let effects = session.handle(
        &context(now),
        finished(turn_id, Err(TurnError::Failed("boom".to_owned()))),
    );

    assert_eq!(session.rollback_floor(), Some(NotificationId(1)));
    assert!(published_floors(&effects).is_empty());
}

fn editor_reply(effects: &[ChatEffect]) -> Option<Result<String, String>> {
    effects.iter().find_map(|effect| match effect {
        ChatEffect::ReplyEditorText(result) => Some(result.clone()),
        _ => None,
    })
}

fn truncated_from(effects: &[ChatEffect]) -> Option<NotificationId> {
    effects.iter().find_map(|effect| match effect {
        ChatEffect::TruncateLog(id) => Some(*id),
        _ => None,
    })
}

fn rollback(target: u64, editor_text: &str) -> ChatEvent {
    ChatEvent::Rollback {
        target: NotificationId(target),
        editor_text: editor_text.to_owned(),
    }
}

#[test]
fn rolling_back_to_a_committed_turn_restores_its_history_and_drops_later_work() {
    let now = Instant::now();
    let mut session = ChatSession::new(now);
    let effects = session.handle(&context(now), user("one", 1));
    let (turn_id, prompt, history, _) = started_turn(&effects).unwrap();
    session.handle(
        &context(now),
        finished(turn_id, answer(&history, &prompt, "a")),
    );

    let effects = session.handle(&context(now), user("two", 2));
    let (turn_id, prompt, history, _) = started_turn(&effects).unwrap();
    session.handle(
        &context(now),
        finished(turn_id, answer(&history, &prompt, "b")),
    );
    assert_eq!(session.history().len(), 4);

    let effects = session.handle(&context(now), rollback(1, "typed"));

    // History is back to before the first turn; both dropped requests are
    // recovered in order, ahead of what was already typed.
    assert_eq!(session.history().len(), 0);
    assert_eq!(truncated_from(&effects), Some(NotificationId(1)));
    assert_eq!(
        editor_reply(&effects),
        Some(Ok("one\n\n\ntwo\n\n\ntyped".to_owned()))
    );
    assert_eq!(notified(&effects, DisplayMessageKind::Status).len(), 1);
    assert_eq!(session.rollback_floor(), None);
    assert_eq!(persisted(&effects), vec![session.history()]);
}

#[test]
fn rolling_back_into_the_in_flight_batch_cancels_the_turn_and_drops_the_queue() {
    let now = Instant::now();
    let mut session = ChatSession::new(now);
    let effects = session.handle(&context(now), user("one", 1));
    let (_, _, _, cancel) = started_turn(&effects).unwrap();
    session.handle(&context(now), game_report("report", 2));
    session.handle(&context(now), user("three", 3));

    let effects = session.handle(&context(now), rollback(1, ""));

    assert!(cancel.is_cancelled());
    assert_eq!(truncated_from(&effects), Some(NotificationId(1)));
    // Reports are not recovered; only the dropped requests appear.
    assert_eq!(
        editor_reply(&effects),
        Some(Ok("one\n\n\nthree".to_owned()))
    );
    assert_eq!(session.chat_state(), ChatState::Idle);
    assert_eq!(session.pending_user_message_count(), 0);
    assert_eq!(session.pending_report_count(), 0);
}

#[test]
fn rolling_back_to_a_queued_input_leaves_the_in_flight_turn_alone() {
    let now = Instant::now();
    let mut session = ChatSession::new(now);
    let effects = session.handle(&context(now), user("one", 1));
    let (_, _, _, cancel) = started_turn(&effects).unwrap();
    session.handle(&context(now), user("two", 2));

    let effects = session.handle(&context(now), rollback(2, "typed"));

    assert!(!cancel.is_cancelled());
    assert_eq!(session.chat_state(), ChatState::Processing);
    assert_eq!(truncated_from(&effects), Some(NotificationId(2)));
    assert_eq!(
        editor_reply(&effects),
        Some(Ok("two\n\n\ntyped".to_owned()))
    );
    // The in-flight input is untouched and is still the floor.
    assert_eq!(session.rollback_floor(), Some(NotificationId(1)));
    assert_eq!(session.pending_user_message_count(), 1);
}

#[test]
fn rolling_back_to_an_ineligible_target_errors_without_changing_anything() {
    let now = Instant::now();
    let mut session = ChatSession::new(now);
    let effects = session.handle(&context(now), user("one", 1));
    let (turn_id, prompt, history, _) = started_turn(&effects).unwrap();
    session.handle(
        &context(now),
        finished(turn_id, answer(&history, &prompt, "a")),
    );

    let effects = session.handle(&context(now), rollback(999, "typed"));

    assert!(matches!(editor_reply(&effects), Some(Err(_))));
    assert!(truncated_from(&effects).is_none());
    assert_eq!(session.history().len(), 2);
    assert_eq!(session.rollback_floor(), Some(NotificationId(1)));
}

#[test]
fn rolling_back_clears_a_block() {
    let now = Instant::now();
    let mut session = ChatSession::new(now);
    let mut context = context(now);
    context.configuration = Ok(None);
    session.handle(&context, user("one", 1));
    assert_eq!(session.chat_state(), ChatState::Blocked);

    let effects = session.handle(&context, rollback(1, ""));

    assert_eq!(session.chat_state(), ChatState::Idle);
    assert_eq!(truncated_from(&effects), Some(NotificationId(1)));
    assert_eq!(editor_reply(&effects), Some(Ok("one".to_owned())));
}

#[test]
fn a_rollback_note_is_sent_once_on_the_next_turn() {
    let now = Instant::now();
    let mut session = ChatSession::new(now);
    let effects = session.handle(&context(now), user("one", 1));
    let (turn_id, prompt, history, _) = started_turn(&effects).unwrap();
    session.handle(
        &context(now),
        finished(turn_id, answer(&history, &prompt, "a")),
    );
    session.handle(&context(now), rollback(1, ""));

    // The first turn after the rollback carries the note.
    let effects = session.handle(&context(now), user("two", 2));
    let (turn_id, prompt, history, _) = started_turn(&effects).unwrap();
    assert!(prompt.included_rollback_note);
    session.handle(
        &context(now),
        finished(turn_id, answer(&history, &prompt, "b")),
    );

    // The next one does not.
    let effects = session.handle(&context(now), user("three", 3));
    let (_, prompt, _, _) = started_turn(&effects).unwrap();
    assert!(!prompt.included_rollback_note);
}

#[test]
fn a_restoration_note_is_sent_once_on_the_next_turn() {
    let now = Instant::now();
    let mut session = ChatSession::new(now);
    session
        .restore_chat_state(
            History::with_test_summary("Durable strategy.", &History::default()),
            Notes::default(),
            "250-01-01:0".to_owned(),
            "250-02-03:400".to_owned(),
        )
        .unwrap();

    let effects = session.handle(&context(now), user("one", 1));
    let (turn_id, prompt, history, _) = started_turn(&effects).unwrap();
    assert!(prompt.included_restoration_note);
    session.handle(
        &context(now),
        finished(turn_id, answer(&history, &prompt, "a")),
    );

    let effects = session.handle(&context(now), user("two", 2));
    let (_, prompt, _, _) = started_turn(&effects).unwrap();
    assert!(!prompt.included_restoration_note);
}

#[test]
fn only_the_newest_fifty_turns_can_be_rolled_back() {
    let now = Instant::now();
    let mut session = ChatSession::new(now);
    for id in 1..=MAX_TURN_RECORDS as u64 + 1 {
        let effects = session.handle(&context(now), user(&format!("m{id}"), id));
        complete_pending_work(&mut session, now, effects);
    }

    // The oldest turn was evicted, so the floor moved to the second oldest and
    // the first input is no longer eligible.
    assert_eq!(session.rollback_floor(), Some(NotificationId(2)));
    let effects = session.handle(&context(now), rollback(1, ""));
    assert!(matches!(editor_reply(&effects), Some(Err(_))));
}

/// The compaction an effect list starts, if it starts one.
fn started_compaction(effects: &[ChatEffect]) -> Option<(u64, History, CancellationToken)> {
    effects.iter().find_map(|effect| match effect {
        ChatEffect::StartCompaction {
            compaction_id,
            history,
            cancel,
            ..
        } => Some((*compaction_id, history.clone(), cancel.clone())),
        _ => None,
    })
}

/// A compaction result that summarizes `recent` under `summary`.
fn compacted(summary: &str, recent: &History) -> Result<CompactionOutput, TurnError> {
    Ok(CompactionOutput {
        history: History::with_test_summary(summary, recent),
    })
}

fn compaction_finished(
    compaction_id: u64,
    result: Result<CompactionOutput, TurnError>,
) -> ChatEvent {
    ChatEvent::CompactionFinished {
        compaction_id,
        result,
    }
}

/// Completes turns until `session` needs to compact before the next turn.
fn drive_past_compaction_threshold(session: &mut ChatSession, now: Instant) {
    for id in 1..=((MAX_HISTORY_MESSAGES as u64 / 2) + 1) {
        let effects = session.handle(&context(now), user(&format!("m{id}"), id));
        let (turn_id, prompt, history, _) =
            started_turn(&effects).expect("a turn starts before the threshold");
        session.handle(
            &context(now),
            finished(turn_id, answer(&history, &prompt, "ok")),
        );
    }
    assert!(should_compact(session.history(), &configuration()));
}

#[test]
fn should_cancel_compaction_and_retry_when_resuming() {
    let now = Instant::now();
    let ctx = context(now);
    let mut session = ChatSession::new(now);
    drive_past_compaction_threshold(&mut session, now);
    let (id, history, cancel) =
        started_compaction(&session.handle(&ctx, user("pending", 901))).unwrap();
    session.handle(&ctx, ChatEvent::SetPaused(true));
    assert!(cancel.is_cancelled());
    session.handle(&ctx, compaction_finished(id, compacted("stale", &history)));
    assert_ne!(session.history().summary(), "stale");
    assert!(started_compaction(&session.handle(&ctx, ChatEvent::SetPaused(false))).is_some());
}

#[test]
fn should_preserve_periodic_source_when_compaction_gates_report_processing() {
    let now = Instant::now();
    let ctx = context(now);
    let mut session = ChatSession::new(now);
    drive_past_compaction_threshold(&mut session, now);
    session.handle(&ctx, game_report("pending", 901));
    session.handle(&ctx, clock(1, false));
    let (id, _, _) = started_compaction(&session.handle(&ctx, clock(2, false))).unwrap();
    let effects = session.handle(
        &ctx,
        compaction_finished(id, compacted("summary", &History::default())),
    );
    let (_, prompt, ..) = started_turn(&effects).unwrap();
    assert_eq!(prompt.kind.telemetry_source(), "periodic_check");
    assert!(!prompt.kind.is_user_interaction());
    assert_eq!(prompt.included_inputs, 2);
}

#[test]
fn should_not_start_a_check_in_after_it_is_disabled_during_compaction() {
    let now = Instant::now();
    let mut ctx = context(now);
    let mut session = ChatSession::new(now);
    session.handle(&ctx, ChatEvent::AutomaticTurnsChanged);
    drive_past_compaction_threshold(&mut session, now);
    session.handle(&ctx, clock(1, false));
    let (id, _, _) = started_compaction(&session.handle(&ctx, clock(2, false))).unwrap();
    ctx.periodic_turns = false;
    session.handle(&ctx, ChatEvent::AutomaticTurnsChanged);
    let effects = session.handle(
        &ctx,
        compaction_finished(id, compacted("summary", &History::default())),
    );
    assert!(started_turn(&effects).is_none());
    assert!(session.queue.is_empty());
}

/// Completes whatever work the effects start — a turn or a compaction — until
/// nothing more is pending, as the real worker would.
fn complete_pending_work(session: &mut ChatSession, now: Instant, mut effects: Vec<ChatEffect>) {
    loop {
        if let Some((turn_id, prompt, history, _)) = started_turn(&effects) {
            effects = session.handle(
                &context(now),
                finished(turn_id, answer(&history, &prompt, "ok")),
            );
            continue;
        }
        if let Some((compaction_id, history, _)) = started_compaction(&effects) {
            effects = session.handle(
                &context(now),
                compaction_finished(compaction_id, compacted("running summary", &history)),
            );
            continue;
        }
        break;
    }
}

#[test]
fn a_large_history_triggers_compaction_before_the_next_turn() {
    let now = Instant::now();
    let mut session = ChatSession::new(now);
    // Complete turns up to the message limit: exactly 20 messages, so no
    // compaction is needed yet even though the verbatim window is smaller.
    for id in 1..=(MAX_HISTORY_MESSAGES as u64 / 2) {
        let effects = session.handle(&context(now), user(&format!("m{id}"), id));
        let (turn_id, prompt, history, _) = started_turn(&effects).expect("a turn starts");
        session.handle(
            &context(now),
            finished(turn_id, answer(&history, &prompt, "ok")),
        );
    }
    assert_eq!(session.history().len(), MAX_HISTORY_MESSAGES);
    assert!(!should_compact(session.history(), &configuration()));

    // One more turn pushes the history past the limit.
    let effects = session.handle(&context(now), user("extra", 900));
    let (turn_id, prompt, history, _) = started_turn(&effects).unwrap();
    session.handle(
        &context(now),
        finished(turn_id, answer(&history, &prompt, "ok")),
    );
    assert!(should_compact(session.history(), &configuration()));

    // The next input compacts first; its turn waits for the result.
    let effects = session.handle(&context(now), user("next", 901));
    let (compaction_id, _, _) = started_compaction(&effects).expect("compaction starts");
    assert!(started_turn(&effects).is_none());
    assert_eq!(session.pending_user_message_count(), 1);

    let current = session.history().clone();
    let effects = session.handle(
        &context(now),
        compaction_finished(compaction_id, compacted("running summary", &current)),
    );
    assert!(started_turn(&effects).is_some());
    assert_eq!(session.history().summary(), "running summary");
    assert_eq!(session.history().len(), COMPACTION_KEEP_RECENT_MESSAGES);
    assert_eq!(notified(&effects, DisplayMessageKind::Status).len(), 1);
}

#[test]
fn a_turn_compacts_when_its_snapshot_exceeds_the_byte_limit() {
    let now = Instant::now();
    let context = context_with_large_input_budget(now);
    let large_text = "\0".repeat(100_000);
    let mut seed_session = ChatSession::new(now);
    let effects = seed_session.handle(&context, user(&large_text, 1));
    let (_, prompt, history, _) = started_turn(&effects).unwrap();
    let history = crate::ai::history_after_turn(&history, &prompt, "seed");
    assert!(!history_exceeds_snapshot_budget(&history));

    let mut session = ChatSession::new(now);
    session
        .restore_chat_state(
            history,
            Notes::default(),
            "250-01-01:0".to_owned(),
            "250-01-01:1".to_owned(),
        )
        .unwrap();
    session.restore_announcement_progress(Some(5), None);
    let effects = session.handle(&context, user(&large_text, 2));
    let (turn_id, prompt, history, _) = started_turn(&effects).unwrap();
    let mut output = answer(&history, &prompt, "done").unwrap();
    output
        .announcement_progress
        .push(crate::ai::AnnouncementProgress {
            urgent: true,
            highest_id: Some(10),
        });
    let effects = session.handle(&context, finished(turn_id, Ok(output)));

    assert!(crate::ai::history_exceeds_snapshot_limit(session.history()));
    assert!(started_compaction(&effects).is_some());
    assert!(persisted(&effects).is_empty());
    assert_eq!(session.newest_processed_urgent_announcement_id, Some(10));
    assert_eq!(
        session.saved_newest_processed_urgent_announcement_id,
        Some(5)
    );
    assert!(session.announcement_progress_unpersisted);
    assert!(session
        .persisted_state(context.next_note_id)
        .to_snapshot_json("250-01-01:0")
        .is_err());
}

#[test]
fn a_stale_successful_save_updates_the_cursor_baseline_without_reverting_newer_progress() {
    let now = Instant::now();
    let ctx = context(now);
    let mut session = ChatSession::new(now);
    session.restore_announcement_progress(Some(5), None);

    let (first_turn, prompt, history, _) =
        started_turn(&session.handle(&ctx, user("first", 1))).unwrap();
    let mut first_output = answer(&history, &prompt, "first answer").unwrap();
    first_output
        .announcement_progress
        .push(crate::ai::AnnouncementProgress {
            urgent: true,
            highest_id: Some(10),
        });
    let first_effects = session.handle(&ctx, finished(first_turn, Ok(first_output)));
    let first_saved_state = first_effects
        .iter()
        .find_map(|effect| match effect {
            ChatEffect::PersistChatState(state) => Some(state.clone()),
            _ => None,
        })
        .expect("the first turn saves its progress");

    let (second_turn, prompt, history, _) =
        started_turn(&session.handle(&ctx, user("second", 2))).unwrap();
    let mut second_output = answer(&history, &prompt, "second answer").unwrap();
    second_output
        .announcement_progress
        .push(crate::ai::AnnouncementProgress {
            urgent: true,
            highest_id: Some(20),
        });
    session.handle(&ctx, finished(second_turn, Ok(second_output)));

    session.handle(
        &ctx,
        ChatEvent::ChatStateSaved {
            state: first_saved_state,
            success: true,
        },
    );

    assert_eq!(
        session.saved_newest_processed_urgent_announcement_id,
        Some(10)
    );
    assert_eq!(session.newest_processed_urgent_announcement_id, Some(20));
    assert!(session.announcement_progress_unpersisted);
}

#[test]
fn a_successful_compaction_replaces_history_and_resumes_the_turn() {
    let now = Instant::now();
    let mut session = ChatSession::new(now);
    drive_past_compaction_threshold(&mut session, now);
    let before = session.history().clone();

    let effects = session.handle(&context(now), user("next", 500));
    let (compaction_id, _, _) = started_compaction(&effects).expect("compaction starts");

    let effects = session.handle(
        &context(now),
        compaction_finished(compaction_id, compacted("SUMMARY", &before)),
    );

    assert_eq!(session.history().summary(), "SUMMARY");
    assert_eq!(session.history().len(), COMPACTION_KEEP_RECENT_MESSAGES);
    assert!(started_turn(&effects).is_some());
    assert_eq!(notified(&effects, DisplayMessageKind::Status).len(), 1);
    assert_eq!(persisted(&effects), vec![session.history()]);
}

#[test]
fn a_successful_compaction_should_allow_two_growing_turns_before_soft_compaction_again() {
    let now = Instant::now();
    let mut session = ChatSession::new(now);
    let mut context = context(now);
    let mut configuration = configuration();
    configuration.context_window_tokens = 32_768;
    configuration.max_output_tokens = 4_096;
    context.configuration = Ok(Some(configuration.clone()));
    drive_past_compaction_threshold(&mut session, now);
    let before = session.history().clone();
    let first_queue = VecDeque::from([AiInput::UserRequest {
        text: "next".to_owned(),
        id: None,
    }]);
    let mut item_count: usize = 2_300;
    let (summary, after_first) = loop {
        let summary = (0..item_count)
            .map(|i| format!("item{i} "))
            .collect::<String>();
        let candidate = History::with_test_summary(&summary, &before);
        let first_prompt =
            build_prompt(&candidate, &first_queue, &configuration, false, None).unwrap();
        let after_first = crate::ai::history_after_turn(&candidate, &first_prompt, "answer");
        let hard_limit_reached = history_exceeds_hard_limit(&after_first, &configuration);
        if should_compact(&after_first, &configuration) && !hard_limit_reached {
            break (summary, after_first);
        }
        item_count = if hard_limit_reached {
            item_count.saturating_sub(100)
        } else {
            item_count + 100
        };
    };
    assert!(should_compact(&after_first, &configuration));
    assert!(!history_exceeds_hard_limit(&after_first, &configuration));

    let effects = session.handle(&context, user("next", 500));
    let (compaction_id, _, _) = started_compaction(&effects).expect("compaction starts");
    let effects = session.handle(
        &context,
        compaction_finished(compaction_id, compacted(&summary, &before)),
    );
    let (turn_id, prompt, history, _) =
        started_turn(&effects).expect("the first normal turn is allowed after compaction");
    session.handle(
        &context,
        finished(turn_id, answer(&history, &prompt, "answer")),
    );
    assert!(should_compact(session.history(), &configuration));

    let effects = session.handle(&context, user("after cooldown", 501));
    let (turn_id, prompt, history, _) =
        started_turn(&effects).expect("the second growing turn is still allowed");
    session.handle(
        &context,
        finished(turn_id, answer(&history, &prompt, "second answer")),
    );

    let effects = session.handle(&context, user("compaction due", 502));
    assert!(started_compaction(&effects).is_some());
    assert!(started_turn(&effects).is_none());
}

#[test]
fn hard_limit_should_override_cooldown_even_without_older_messages() {
    let now = Instant::now();
    let mut session = ChatSession::new(now);
    let mut context = context(now);
    let mut configuration = configuration();
    configuration.context_window_tokens = 16_384;
    configuration.max_output_tokens = 8_192;
    context.configuration = Ok(Some(configuration));
    session
        .restore_chat_state(
            History::with_test_summary(
                &(0..4_000).map(|i| format!("item{i} ")).collect::<String>(),
                &History::default(),
            ),
            Notes::default(),
            "250-01-01:0".to_owned(),
            "250-01-02:0".to_owned(),
        )
        .unwrap();

    let effects = session.handle(&context, user("summarize again", 500));

    assert!(started_compaction(&effects).is_some());
    assert!(started_turn(&effects).is_none());
}

#[test]
fn a_failed_compaction_blocks_without_changing_history() {
    let now = Instant::now();
    let mut session = ChatSession::new(now);
    drive_past_compaction_threshold(&mut session, now);
    let before = session.history().clone();

    let effects = session.handle(&context(now), user("next", 500));
    let (compaction_id, _, _) = started_compaction(&effects).unwrap();

    let effects = session.handle(
        &context(now),
        compaction_finished(compaction_id, Err(TurnError::Failed("boom".to_owned()))),
    );

    assert_eq!(session.chat_state(), ChatState::Blocked);
    assert_eq!(session.history().summary(), before.summary());
    assert_eq!(session.history().len(), before.len());
    assert!(effects.iter().any(|e| matches!(
        e,
        ChatEffect::Block { reason } if reason.contains("compaction failed") && reason.contains("boom")
    )));
}

#[test]
fn a_cancelled_compaction_does_not_block_or_change_history() {
    let now = Instant::now();
    let mut session = ChatSession::new(now);
    drive_past_compaction_threshold(&mut session, now);
    let before = session.history().clone();

    let effects = session.handle(&context(now), user("next", 500));
    let (compaction_id, _, _) = started_compaction(&effects).unwrap();

    session.handle(
        &context(now),
        compaction_finished(compaction_id, Err(TurnError::Cancelled)),
    );

    assert_eq!(session.chat_state(), ChatState::Idle);
    assert_eq!(session.history().summary(), before.summary());
    assert_eq!(session.history().len(), before.len());
}

#[test]
fn a_stale_compaction_result_is_ignored() {
    let now = Instant::now();
    let mut session = ChatSession::new(now);
    drive_past_compaction_threshold(&mut session, now);
    let before = session.history().clone();

    let effects = session.handle(&context(now), user("next", 500));
    let (compaction_id, _, _) = started_compaction(&effects).unwrap();

    // A rollback cancels the compaction and restores older history.
    session.handle(&context(now), rollback(1, ""));
    let restored = session.history().clone();
    assert_eq!(restored.len(), 0);

    // The late result must not be applied.
    session.handle(
        &context(now),
        compaction_finished(compaction_id, compacted("STALE", &before)),
    );

    assert_eq!(session.history().summary(), restored.summary());
    assert_ne!(session.history().summary(), "STALE");
    assert_eq!(session.history().len(), restored.len());
}

#[test]
fn rollback_cancels_in_flight_compaction() {
    let now = Instant::now();
    let mut session = ChatSession::new(now);
    drive_past_compaction_threshold(&mut session, now);

    let effects = session.handle(&context(now), user("next", 500));
    let (_, _, cancel) = started_compaction(&effects).unwrap();
    assert!(!cancel.is_cancelled());

    session.handle(&context(now), rollback(1, ""));

    assert!(cancel.is_cancelled());
}
