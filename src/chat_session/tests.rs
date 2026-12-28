use super::*;
use crate::ai::{build_prompt, history_exceeds_hard_limit, should_compact};
use crate::ai::{COMPACTION_KEEP_RECENT_MESSAGES, MAX_HISTORY_MESSAGES};
use crate::notes::{Note, NoteSource, Notes};
use genai::adapter::AdapterKind;
use std::time::Duration;
use tokio::time::Instant;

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
        pricing: crate::ai_config::ModelPricing::default(),
    }
}

fn context(_now: Instant) -> Context {
    Context {
        configuration: Ok(Some(configuration())),
        event_turns: true,
        periodic_turns: true,
        next_note_id: 1,
        budget: crate::budget::BudgetAssessment::Allowed,
        game: GameObservation::default(),
    }
}

fn checkin(day: u32) -> String {
    format!("00250-01-{day:02}F02:00:00")
}

fn game_state_line(ticks: &str, urgent: &str, mundane: &str, paused: &str) -> String {
    format!(
        "Game state: {ticks}; new unprocessed urgent announcements: {urgent}; new unprocessed mundane announcements: {mundane}; game paused: {paused}.\n"
    )
}

fn limit_reached() -> crate::budget::BudgetAssessment {
    crate::budget::BudgetAssessment::Violation(crate::budget::BudgetViolation::LimitReached {
        expenditure: 2.0,
        limit: 2.0,
    })
}

#[test]
fn should_pause_and_keep_the_prompt_queued_when_the_spending_limit_is_reached() {
    let now = Instant::now();
    let mut ctx = context(now);
    ctx.budget = limit_reached();
    let mut session = ChatSession::new();

    let effects = session.user_request(&ctx, "Question".to_owned(), Some(NotificationId(1)));

    assert!(started_turn(&effects).is_none());
    assert!(effects.iter().any(|effect| matches!(
        effect,
        ChatEffect::BudgetViolation(crate::budget::BudgetViolation::LimitReached { .. })
    )));
    assert_eq!(session.pending_request_count(), 1);
    assert_eq!(session.chat_state(), ChatState::Paused);
    assert!(session.is_budget_paused());
}

#[test]
fn should_not_start_the_next_queued_turn_when_a_completed_turn_overshoots_the_limit() {
    let now = Instant::now();
    let mut ctx = context(now);
    let mut session = ChatSession::new();
    let (id, prompt, history, _) =
        started_turn(&session.user_request(&ctx, "First".to_owned(), Some(NotificationId(1))))
            .unwrap();
    assert!(started_turn(&session.user_request(
        &ctx,
        "Second".to_owned(),
        Some(NotificationId(2))
    ))
    .is_none());

    ctx.budget = limit_reached();
    let effects = session.turn_finished(&ctx, id, answer(&history, &prompt, "Answer"));

    assert!(started_turn(&effects).is_none());
    assert!(effects.iter().any(|effect| matches!(
        effect,
        ChatEffect::BudgetViolation(crate::budget::BudgetViolation::LimitReached { .. })
    )));
    assert_eq!(session.pending_request_count(), 1);
    assert_eq!(session.chat_state(), ChatState::Paused);
}

#[test]
fn should_keep_processing_paused_when_budget_values_change_until_explicit_resume() {
    let now = Instant::now();
    let mut ctx = context(now);
    ctx.budget = limit_reached();
    let mut session = ChatSession::new();
    session.user_request(&ctx, "Question".to_owned(), Some(NotificationId(1)));

    ctx.budget = crate::budget::BudgetAssessment::Allowed;
    let effects = session.enforce_budget(&ctx);
    assert!(started_turn(&effects).is_none());
    assert_eq!(session.chat_state(), ChatState::Paused);

    let effects = session.set_paused(&ctx, false);
    assert!(started_turn(&effects).is_some());
    assert!(!session.is_budget_paused());
}

#[test]
fn should_refuse_to_resume_a_budget_pause_while_the_violation_remains() {
    let now = Instant::now();
    let mut ctx = context(now);
    ctx.budget = limit_reached();
    let mut session = ChatSession::new();
    session.user_request(&ctx, "Question".to_owned(), Some(NotificationId(1)));

    let effects = session.set_paused(&ctx, false);

    assert!(started_turn(&effects).is_none());
    assert!(effects.iter().any(|effect| matches!(
        effect,
        ChatEffect::BudgetViolation(crate::budget::BudgetViolation::LimitReached { .. })
    )));
    assert_eq!(session.chat_state(), ChatState::Paused);
    assert!(session.is_budget_paused());
}

#[test]
fn should_coalesce_urgent_announcements_while_automatic_turns_are_disabled() {
    let now = Instant::now();
    let mut ctx = context(now);
    ctx.event_turns = false;
    let mut session = ChatSession::new();
    assert!(started_turn(&session.urgent_announcement(&ctx, 10)).is_none());
    session.urgent_announcement(&ctx, 12);
    session.urgent_announcement(&ctx, 11);
    assert!(matches!(
        session.queue.front(),
        Some(AiInput::UrgentAnnouncements { through_id: 12 })
    ));
    assert_eq!(session.queue.len(), 1);
}

#[test]
fn should_start_queued_urgent_announcements_when_event_turns_are_enabled() {
    let now = Instant::now();
    let mut ctx = context(now);
    ctx.event_turns = false;
    let mut session = ChatSession::new();
    session.urgent_announcement(&ctx, 10);
    ctx.event_turns = true;
    assert!(started_turn(&session.automatic_turns_changed(&ctx)).is_some());
}

#[test]
fn should_not_start_urgent_announcements_after_an_in_flight_turn_when_event_turns_are_disabled() {
    let now = Instant::now();
    let mut ctx = context(now);
    ctx.event_turns = false;
    let mut session = ChatSession::new();
    let (id, prompt, history, _) =
        started_turn(&session.user_request(&ctx, "Question".to_owned(), Some(NotificationId(1))))
            .unwrap();
    session.urgent_announcement(&ctx, 10);
    let effects = session.turn_finished(&ctx, id, answer(&history, &prompt, "Answer"));
    assert!(started_turn(&effects).is_none());
    assert_eq!(session.pending_report_count(), 1);
}

#[test]
fn should_retain_unretrieved_urgent_announcements_without_retrying_automatically() {
    let now = Instant::now();
    let ctx = context(now);
    let mut session = ChatSession::new();
    let (id, prompt, history, _) = started_turn(&session.urgent_announcement(&ctx, 10)).unwrap();
    let effects = session.turn_finished(&ctx, id, answer(&history, &prompt, "NO_COMMENT"));
    assert!(started_turn(&effects).is_none());
    assert!(session.queue.is_empty());
    assert_eq!(session.highest_observed_urgent_announcement_id, Some(10));
    session.user_request(&ctx, "What happened?".to_owned(), Some(NotificationId(1)));
    assert!(session
        .queue
        .iter()
        .any(|input| matches!(input, AiInput::UrgentAnnouncements { through_id: 10 })));
}

#[test]
fn should_preserve_newer_urgent_announcements_when_an_older_turn_finishes() {
    let now = Instant::now();
    let ctx = context(now);
    let mut session = ChatSession::new();
    let (id, prompt, history, _) = started_turn(&session.urgent_announcement(&ctx, 10)).unwrap();
    session.urgent_announcement(&ctx, 20);
    let mut output = answer(&history, &prompt, "NO_COMMENT").unwrap();
    output
        .announcement_progress
        .push(crate::ai::AnnouncementProgress {
            urgent: true,
            highest_id: Some(10),
        });
    let effects = session.turn_finished(&ctx, id, Ok(output));
    assert!(started_turn(&effects).is_some());
    assert!(matches!(
        session.queue.front(),
        Some(AiInput::UrgentAnnouncements { through_id: 20 })
    ));
}

#[test]
fn should_not_retry_a_newer_signal_when_the_turn_already_retrieved_it() {
    let now = Instant::now();
    let ctx = context(now);
    let mut session = ChatSession::new();
    let (id, prompt, history, _) = started_turn(&session.urgent_announcement(&ctx, 10)).unwrap();
    session.urgent_announcement(&ctx, 20);
    let mut output = answer(&history, &prompt, "NO_COMMENT").unwrap();
    output
        .announcement_progress
        .push(crate::ai::AnnouncementProgress {
            urgent: true,
            highest_id: Some(20),
        });
    let effects = session.turn_finished(&ctx, id, Ok(output));
    assert!(started_turn(&effects).is_none());
    assert!(session.queue.is_empty());
}

#[test]
fn should_retry_highest_urgent_announcement_when_an_older_signal_arrives() {
    let now = Instant::now();
    let ctx = context(now);
    let mut session = ChatSession::new();
    let (id, prompt, history, _) = started_turn(&session.urgent_announcement(&ctx, 20)).unwrap();
    session.turn_finished(&ctx, id, answer(&history, &prompt, "NO_COMMENT"));
    let (_, prompt, _, _) = started_turn(&session.urgent_announcement(&ctx, 10)).unwrap();
    assert!(matches!(
        session.queue.front(),
        Some(AiInput::UrgentAnnouncements { through_id: 20 })
    ));
    assert_eq!(prompt.included_inputs, 1);
}

#[test]
fn should_include_parked_urgent_announcements_in_a_periodic_check() {
    let now = Instant::now();
    let ctx = context(now);
    let mut session = ChatSession::new();
    let (id, prompt, history, _) = started_turn(&session.urgent_announcement(&ctx, 20)).unwrap();
    session.turn_finished(&ctx, id, answer(&history, &prompt, "NO_COMMENT"));
    let (_, prompt, _, _) = started_turn(&session.periodic_check_due(&ctx, checkin(1))).unwrap();
    assert_eq!(prompt.included_inputs, 2);
    assert!(session
        .queue
        .iter()
        .any(|input| matches!(input, AiInput::UrgentAnnouncements { through_id: 20 })));
}

#[test]
fn should_park_urgent_announcements_after_partial_retrieval() {
    let now = Instant::now();
    let ctx = context(now);
    let mut session = ChatSession::new();
    let (id, prompt, history, _) = started_turn(&session.urgent_announcement(&ctx, 20)).unwrap();
    let mut output = answer(&history, &prompt, "NO_COMMENT").unwrap();
    output
        .announcement_progress
        .push(crate::ai::AnnouncementProgress {
            urgent: true,
            highest_id: Some(10),
        });
    let effects = session.turn_finished(&ctx, id, Ok(output));
    assert!(started_turn(&effects).is_none());
    session.user_request(&ctx, "What happened?".to_owned(), Some(NotificationId(1)));
    assert!(session
        .queue
        .iter()
        .any(|input| matches!(input, AiInput::UrgentAnnouncements { through_id: 20 })));
}

#[test]
fn should_retain_urgent_announcements_when_a_turn_fails() {
    let now = Instant::now();
    let ctx = context(now);
    let mut session = ChatSession::new();
    let (id, _, _, _) = started_turn(&session.urgent_announcement(&ctx, 20)).unwrap();
    let effects = session.turn_finished(&ctx, id, Err(TurnError::Failed("failure".into())));
    assert!(started_turn(&effects).is_none());
    assert!(matches!(
        session.queue.front(),
        Some(AiInput::UrgentAnnouncements { through_id: 20 })
    ));
    session.resume();
    assert!(started_turn(&session.user_request(
        &ctx,
        "Continue".to_owned(),
        Some(NotificationId(1))
    ))
    .is_some());
}

#[test]
fn should_retain_urgent_announcements_when_a_turn_is_paused() {
    let now = Instant::now();
    let ctx = context(now);
    let mut session = ChatSession::new();
    let (_, _, _, cancellation) = started_turn(&session.urgent_announcement(&ctx, 20)).unwrap();
    session.set_paused(&ctx, true);
    assert!(cancellation.is_cancelled());
    assert!(started_turn(&session.set_paused(&ctx, false)).is_some());
}

#[test]
fn should_retry_urgent_announcements_after_progress_cannot_be_saved() {
    let now = Instant::now();
    let ctx = context(now);
    let mut session = ChatSession::new();
    let (id, prompt, history, _) = started_turn(&session.urgent_announcement(&ctx, 20)).unwrap();
    let mut output = answer(&history, &prompt, "NO_COMMENT").unwrap();
    output
        .announcement_progress
        .push(crate::ai::AnnouncementProgress {
            urgent: true,
            highest_id: Some(20),
        });
    let effects = session.turn_finished(&ctx, id, Ok(output));
    let saved = effects
        .iter()
        .find_map(|effect| match effect {
            ChatEffect::PersistChatState(state) => Some(state.clone()),
            _ => None,
        })
        .unwrap();
    session.chat_state_saved(saved, false);
    session.user_request(&ctx, "Continue".to_owned(), Some(NotificationId(1)));
    assert!(session
        .queue
        .iter()
        .any(|input| matches!(input, AiInput::UrgentAnnouncements { through_id: 20 })));
}

fn context_with_large_input_budget(_now: Instant) -> Context {
    let mut configuration = configuration();
    configuration.context_window_tokens = 2_000_000;
    Context {
        configuration: Ok(Some(configuration)),
        event_turns: true,
        periodic_turns: true,
        next_note_id: 1,
        budget: crate::budget::BudgetAssessment::Allowed,
        game: GameObservation::default(),
    }
}

fn knowledge_update() -> crate::knowledge::KnowledgeChanges {
    let article = crate::knowledge::Article {
        id: "new-reference".into(),
        title: "New reference".into(),
        sources: Vec::new(),
        keywords: Vec::new(),
        text: "Reference text".into(),
    };
    crate::knowledge::KnowledgeChanges::between(&[], &[article])
}

#[test]
fn should_persist_acknowledged_knowledge_when_an_automatic_turn_is_suppressed() {
    let now = Instant::now();
    let ctx = context(now);
    let mut session = ChatSession::new();
    session.set_knowledge_versions(Default::default());
    let (id, prompt, history, _) =
        started_turn(&session.knowledge_update(&ctx, knowledge_update(), Some(NotificationId(1))))
            .unwrap();
    let effects = session.turn_finished(&ctx, id, answer(&history, &prompt, "NO_COMMENT"));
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
    let mut session = ChatSession::new();
    session.set_knowledge_versions(Default::default());
    let (id, _, _, _) =
        started_turn(&session.knowledge_update(&ctx, knowledge_update(), Some(NotificationId(1))))
            .unwrap();
    session.turn_finished(&ctx, id, Err(TurnError::Failed("test failure".into())));
    assert!(session.knowledge_versions.as_deref().unwrap().is_empty());
    assert!(session.has_pending_knowledge_changes());
}

#[test]
fn should_acknowledge_only_versions_included_in_an_in_flight_turn() {
    let now = Instant::now();
    let ctx = context(now);
    let mut session = ChatSession::new();
    session.set_knowledge_versions(Default::default());
    let (id, prompt, history, _) =
        started_turn(&session.knowledge_update(&ctx, knowledge_update(), Some(NotificationId(1))))
            .unwrap();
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
    session.knowledge_update(
        &ctx,
        crate::knowledge::KnowledgeChanges::from_versions(&first, &second, &[updated], 2),
        Some(NotificationId(2)),
    );
    let effects = session.turn_finished(&ctx, id, answer(&history, &prompt, "NO_COMMENT"));
    assert_eq!(session.knowledge_versions.as_deref(), Some(&first));
    let (next_id, next_prompt, next_history, _) = started_turn(&effects).unwrap();
    session.turn_finished(
        &ctx,
        next_id,
        answer(&next_history, &next_prompt, "NO_COMMENT"),
    );
    assert_eq!(session.knowledge_versions.as_deref(), Some(&second));
}

#[test]
fn should_share_the_knowledge_baseline_across_turns_without_updates() {
    let now = Instant::now();
    let ctx = context(now);
    let mut session = ChatSession::new();
    session.set_knowledge_versions(Default::default());
    for id in 1..=2 {
        let (turn_id, prompt, history, _) =
            started_turn(&session.user_request(&ctx, "hello".to_owned(), Some(NotificationId(id))))
                .unwrap();
        session.turn_finished(&ctx, turn_id, answer(&history, &prompt, "hello"));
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
    let mut session = ChatSession::new();
    session.set_knowledge_versions(Default::default());
    let (id, prompt, history, _) =
        started_turn(&session.knowledge_update(&ctx, knowledge_update(), Some(NotificationId(1))))
            .unwrap();
    session.turn_finished(&ctx, id, answer(&history, &prompt, "NO_COMMENT"));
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
    let mut session = ChatSession::new();
    session.set_knowledge_versions(Default::default());
    let (id, prompt, history, _) =
        started_turn(&session.knowledge_update(&ctx, knowledge_update(), Some(NotificationId(1))))
            .unwrap();
    session.turn_finished(&ctx, id, answer(&history, &prompt, "noted"));
    session
        .rollback(&ctx, NotificationId(1), String::new())
        .0
        .unwrap();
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
            ChatEffect::Notify(message) if message.kind() == kind => {
                Some(message.explicit_text().to_owned())
            }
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

#[test]
fn should_cancel_and_retry_pending_inputs_when_paused_and_resumed() {
    let now = Instant::now();
    let ctx = context(now);
    let mut session = ChatSession::new();
    let (id, prompt, history, cancel) =
        started_turn(&session.user_request(&ctx, "question".to_owned(), Some(NotificationId(1))))
            .unwrap();

    let paused = session.set_paused(&ctx, true);
    assert!(cancel.is_cancelled());
    assert_eq!(session.chat_state(), ChatState::Paused);
    assert_eq!(
        transitions(&paused),
        vec![(1, InputState::Processing, InputState::Pending)]
    );
    assert!(started_turn(&session.knowledge_update(
        &ctx,
        knowledge_update(),
        Some(NotificationId(2))
    ))
    .is_none());
    assert!(started_turn(&session.periodic_check_due(&ctx, checkin(2))).is_none());
    session.turn_finished(&ctx, id, answer(&history, &prompt, "stale"));
    assert!(session.history().is_empty());

    let resumed = session.set_paused(&ctx, false);
    let (id, prompt, history, _) =
        started_turn(&resumed).expect("pending user input should resume");
    assert_eq!(prompt.included_inputs, 3);
    let next = session.turn_finished(&ctx, id, answer(&history, &prompt, "done"));
    assert!(started_turn(&next).is_none());
    assert_eq!(session.pending_report_count(), 0);
}

#[test]
fn should_keep_pause_state_when_the_fortress_changes() {
    let now = Instant::now();
    let mut session = ChatSession::new();
    session.set_paused(&context(now), true);
    session.reset_for_fortress();
    assert_eq!(session.chat_state(), ChatState::Paused);
    assert!(started_turn(&session.user_request(
        &context(now),
        "question".to_owned(),
        Some(NotificationId(1))
    ))
    .is_none());
}

#[test]
fn should_preserve_failure_block_when_pausing_and_resuming() {
    let now = Instant::now();
    let ctx = context(now);
    let mut session = ChatSession::new();
    let (id, _, _, _) =
        started_turn(&session.user_request(&ctx, "question".to_owned(), Some(NotificationId(1))))
            .unwrap();
    session.turn_finished(&ctx, id, Err(TurnError::Failed("failure".to_owned())));
    session.set_paused(&ctx, true);
    let resumed = session.set_paused(&ctx, false);
    assert_eq!(session.chat_state(), ChatState::Blocked);
    assert!(started_turn(&resumed).is_none());
}

#[test]
fn should_warn_player_when_a_successful_answer_reached_an_exploration_budget() {
    let now = Instant::now();
    let ctx = context(now);
    let mut session = ChatSession::new();
    let (id, prompt, history, _) = started_turn(&session.user_request(
        &ctx,
        "investigate".to_owned(),
        Some(NotificationId(1)),
    ))
    .unwrap();
    let mut result = answer(&history, &prompt, "Evidence so far.").unwrap();
    result.exploration_limited = true;
    let effects = session.turn_finished(&ctx, id, Ok(result));
    assert!(notified(&effects, DisplayMessageKind::Warning)
        .iter()
        .any(|message| message.contains("may be incomplete")));
}

#[test]
fn a_user_request_starts_a_turn_right_away() {
    let now = Instant::now();
    let mut session = ChatSession::new();
    let effects = session.user_request(&context(now), "hello".to_owned(), Some(NotificationId(1)));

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
    let mut session = ChatSession::new();
    let mut context = context(now);
    context.next_note_id = 2;

    let effects = session.remember_note(
        &context,
        "n1".to_owned(),
        "Finish the west wall.".to_owned(),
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
    let mut session = ChatSession::new();
    session.notes = crate::notes::tests::from_records(vec![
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

    let started = session.user_request(&context, "Question".to_owned(), Some(NotificationId(1)));
    let (turn_id, prompt, history, _) = started_turn(&started).unwrap();
    session.turn_finished(&context, turn_id, answer(&history, &prompt, "Answer"));
    session.notes = crate::notes::tests::from_records(vec![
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

    let (reply, effects) = session.rollback(&context, NotificationId(1), String::new());
    reply.unwrap();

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

fn automatic_texts(effects: &[ChatEffect]) -> Vec<(u64, String, String)> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            ChatEffect::SetAutomaticText {
                notification_id,
                automatic_prefix,
                automatic_suffix,
            } => Some((
                notification_id.0,
                automatic_prefix.clone(),
                automatic_suffix.clone(),
            )),
            _ => None,
        })
        .collect()
}

fn automatic_prompt_cards(effects: &[ChatEffect]) -> Vec<DisplayMessage> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            ChatEffect::Notify(message) if message.kind() == DisplayMessageKind::Automatic => {
                Some(message.clone())
            }
            _ => None,
        })
        .collect()
}

#[test]
fn should_announce_a_fully_automatic_prompt_when_its_turn_starts() {
    let now = Instant::now();
    let ctx = context(now);
    let mut session = ChatSession::new();
    let effects = session.periodic_check_due(&ctx, checkin(2));
    let (_, prompt, ..) = started_turn(&effects).unwrap();

    let cards = automatic_prompt_cards(&effects);
    assert_eq!(cards.len(), 1);
    assert_eq!(cards[0].kind(), DisplayMessageKind::Automatic);
    assert_eq!(cards[0].explicit_text(), "");
    assert_eq!(cards[0].automatic_prefix(), prompt.content());
    assert!(!cards[0].beep());
    assert_eq!(cards[0].input_state(), None);
}

#[test]
fn should_not_announce_a_separate_automatic_prompt_with_a_user_request() {
    let now = Instant::now();
    let ctx = context(now);
    let mut session = ChatSession::new();
    session.set_paused(&ctx, true);
    session.user_request(&ctx, "question".to_owned(), Some(NotificationId(7)));
    session.urgent_announcement(&ctx, 42);
    let effects = session.set_paused(&ctx, false);

    assert!(automatic_prompt_cards(&effects).is_empty());
    assert_eq!(automatic_texts(&effects).len(), 1);
}

#[test]
fn should_attach_prefix_and_suffix_to_a_single_user_request_notification() {
    let now = Instant::now();
    let ctx = context(now);
    let mut session = ChatSession::new();
    session.set_paused(&ctx, true);
    session.user_request(&ctx, "question".to_owned(), Some(NotificationId(7)));
    session.urgent_announcement(&ctx, 42);
    let effects = session.set_paused(&ctx, false);

    assert_eq!(
        automatic_texts(&effects),
        vec![(
            7,
            format!(
                "{}Player messages:\n\n",
                game_state_line("ticks since the last prompt unknown", "yes", "no", "unknown")
            ),
            "\n\nAutomatic context (not player messages):\nUrgent announcements are available through ID 42. Call get_next_urgent_announcements and continue while has_more is true.".to_owned()
        )]
    );
}

#[test]
fn should_attach_prefix_to_first_and_suffix_to_last_batched_user_request_notification() {
    let now = Instant::now();
    let ctx = context(now);
    let mut session = ChatSession::new();
    session.set_paused(&ctx, true);
    session.user_request(&ctx, "first".to_owned(), Some(NotificationId(1)));
    session.user_request(&ctx, "second".to_owned(), Some(NotificationId(2)));
    session.urgent_announcement(&ctx, 42);
    let effects = session.set_paused(&ctx, false);

    let automatic = automatic_texts(&effects);
    assert_eq!(automatic.len(), 2);
    assert_eq!(
        automatic[0],
        (
            1,
            format!(
                "{}Player messages:\n\n",
                game_state_line(
                    "ticks since the last prompt unknown",
                    "yes",
                    "no",
                    "unknown"
                )
            ),
            String::new()
        )
    );
    assert_eq!(automatic[1].0, 2);
    assert_eq!(automatic[1].1, "");
    assert!(automatic[1]
        .2
        .starts_with("\n\nAutomatic context (not player messages):"));
    assert!(automatic[1].2.contains("through ID 42"));
}

#[test]
fn a_successful_turn_answers_commits_history_and_goes_idle() {
    let now = Instant::now();
    let mut session = ChatSession::new();
    let effects = session.user_request(&context(now), "hello".to_owned(), Some(NotificationId(1)));
    let (turn_id, prompt, history, _) = started_turn(&effects).unwrap();

    let effects = session.turn_finished(&context(now), turn_id, answer(&history, &prompt, "hi"));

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
    let mut session = ChatSession::new();
    let effects = session.user_request(&context(now), "first".to_owned(), Some(NotificationId(1)));
    let (turn_id, prompt, history, _) = started_turn(&effects).unwrap();

    let effects = session.user_request(&context(now), "second".to_owned(), Some(NotificationId(2)));
    assert!(started_turn(&effects).is_none());
    assert!(published(&effects).is_empty());
    assert_eq!(session.pending_request_count(), 2);

    let effects = session.turn_finished(&context(now), turn_id, answer(&history, &prompt, "one"));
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
    let mut session = ChatSession::new();
    let effects = session.user_request(&context(now), "hello".to_owned(), Some(NotificationId(1)));
    let (turn_id, ..) = started_turn(&effects).unwrap();

    let effects = session.turn_finished(
        &context(now),
        turn_id,
        Err(TurnError::Failed("boom".to_owned())),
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
    assert_eq!(session.pending_request_count(), 1);
    assert_eq!(session.history().len(), 0);
    assert!(persisted(&effects).is_empty());
}

#[test]
fn nothing_starts_while_blocked_until_resumed() {
    let now = Instant::now();
    let mut session = ChatSession::new();
    let effects = session.user_request(&context(now), "hello".to_owned(), Some(NotificationId(1)));
    let (turn_id, ..) = started_turn(&effects).unwrap();
    session.turn_finished(
        &context(now),
        turn_id,
        Err(TurnError::Failed("boom".to_owned())),
    );

    let effects = session.user_request(&context(now), "again".to_owned(), Some(NotificationId(2)));
    assert!(started_turn(&effects).is_none());
    assert_eq!(session.chat_state(), ChatState::Blocked);

    let effects = session.resume();
    assert_eq!(published(&effects), vec![ChatState::Idle]);
    // Resuming alone sends nothing; the next input does, and it carries every
    // request retained during the block.
    assert!(started_turn(&effects).is_none());

    let effects = session.user_request(&context(now), "third".to_owned(), Some(NotificationId(3)));
    let (_, prompt, ..) = started_turn(&effects).expect("the next input sends the queue");
    assert_eq!(prompt.included_inputs, 3);
}

#[test]
fn a_request_without_a_configuration_blocks_and_keeps_the_input() {
    let now = Instant::now();
    let mut session = ChatSession::new();
    let mut context = context(now);
    context.configuration = Ok(None);

    let effects = session.user_request(&context, "hello".to_owned(), Some(NotificationId(1)));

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
    let mut session = ChatSession::new();
    let mut context = context(now);
    context.configuration = Err("cannot read configuration".to_owned());

    let effects = session.user_request(&context, "hello".to_owned(), Some(NotificationId(1)));

    assert!(effects.iter().any(|e| matches!(
        e,
        ChatEffect::Block { reason } if reason.contains("cannot read configuration")
    )));
}

#[test]
fn should_retain_batched_signals_and_player_input_when_paused() {
    let ctx = context(Instant::now());
    let mut session = ChatSession::new();
    let effects = session.handle_player_with_signals(
        &ctx,
        "question".into(),
        NotificationId(1),
        Some(42),
        Some("00250-01-01F02:00:00".into()),
    );
    let (turn_id, prompt, _, cancel) = started_turn(&effects).unwrap();
    assert_eq!(prompt.included_inputs, 3);
    session.set_paused(&ctx, true);
    assert!(cancel.is_cancelled());
    session.turn_finished(&ctx, turn_id, Err(TurnError::Cancelled));
    assert_eq!(session.pending_request_count(), 1);
    assert_eq!(session.pending_urgent_announcement_id(), Some(42));
    assert_eq!(session.pending_checkin_date(), Some("00250-01-01F02:00:00"));
    let (_, resumed_prompt, _, _) = started_turn(&session.set_paused(&ctx, false)).unwrap();
    assert_eq!(resumed_prompt.included_inputs, 3);
}

#[test]
fn cancelling_an_unnotified_turn_discards_its_hidden_input() {
    let now = Instant::now();
    let mut session = ChatSession::new();
    let effects =
        session.startup_orientation(&context(now), "[Automatic session start]".to_owned());
    let (turn_id, _, _, cancel) = started_turn(&effects).unwrap();

    session.discard_unnotified_work();
    assert!(cancel.is_cancelled());
    session.turn_finished(&context(now), turn_id, Err(TurnError::Cancelled));

    assert_eq!(session.pending_request_count(), 0);
    assert_eq!(session.chat_state(), ChatState::Idle);
}

#[test]
fn should_ignore_an_orientation_request_while_another_is_queued() {
    let now = Instant::now();
    let ctx = context(now);
    let mut session = ChatSession::new();
    session.set_paused(&ctx, true);
    session.startup_orientation(&ctx, "[Automatic session start]".to_owned());
    session.startup_orientation(&ctx, "[Automatic session start]".to_owned());

    assert_eq!(session.pending_request_count(), 1);
    let (_, prompt, _, _) = started_turn(&session.set_paused(&ctx, false)).unwrap();
    assert_eq!(prompt.kind, crate::ai::PromptKind::StartupOrientation);
    assert_eq!(prompt.included_inputs, 1);
    assert_eq!(
        prompt
            .content()
            .matches("[Automatic session start]")
            .count(),
        1
    );
}

#[test]
fn should_ignore_an_orientation_request_while_another_is_in_flight() {
    let now = Instant::now();
    let ctx = context(now);
    let mut session = ChatSession::new();
    let (turn_id, prompt, history, _) =
        started_turn(&session.startup_orientation(&ctx, "orientation".to_owned())).unwrap();

    session.startup_orientation(&ctx, "orientation".to_owned());
    let effects = session.turn_finished(&ctx, turn_id, answer(&history, &prompt, "Welcome."));

    assert!(started_turn(&effects).is_none());
    assert_eq!(session.pending_request_count(), 0);
    assert_eq!(session.chat_state(), ChatState::Idle);
}

#[test]
fn should_discard_deferred_orientation_without_losing_visible_inputs_when_unloaded() {
    let now = Instant::now();
    let ctx = context(now);
    let mut session = ChatSession::new();
    session.set_paused(&ctx, true);
    session.startup_orientation(&ctx, "[Automatic session start]".to_owned());
    session.user_request(&ctx, "Keep this".to_owned(), Some(NotificationId(1)));
    session.knowledge_update(&ctx, knowledge_update(), Some(NotificationId(2)));
    session.discard_unnotified_work();
    assert_eq!(session.pending_request_count(), 1);
    assert_eq!(session.pending_report_count(), 1);
    let (_, prompt, _, _) =
        started_turn(&session.set_paused(&ctx, false)).expect("visible input remains pending");
    assert_eq!(prompt.through, Some(NotificationId(2)));
}

#[test]
fn should_preserve_an_in_flight_user_request_when_discarding_queued_orientation() {
    let now = Instant::now();
    let ctx = context(now);
    let mut session = ChatSession::new();
    let (id, prompt, history, cancel) =
        started_turn(&session.user_request(&ctx, "first".to_owned(), Some(NotificationId(1))))
            .unwrap();
    session.startup_orientation(&ctx, "[Automatic session start]".to_owned());
    session.knowledge_update(&ctx, knowledge_update(), Some(NotificationId(2)));
    session.discard_unnotified_work();
    assert!(!cancel.is_cancelled());
    let effects = session.turn_finished(&ctx, id, answer(&history, &prompt, "done"));
    let (_, next, _, _) = started_turn(&effects).expect("report remains pending");
    assert_eq!(next.through, Some(NotificationId(2)));
}

#[test]
fn a_report_from_a_turn_that_is_not_in_flight_is_ignored() {
    let now = Instant::now();
    let mut session = ChatSession::new();
    let effects = session.user_request(&context(now), "hello".to_owned(), Some(NotificationId(1)));
    let (turn_id, prompt, history, _) = started_turn(&effects).unwrap();

    let stale = session.turn_finished(
        &context(now),
        turn_id + 7,
        answer(&history, &prompt, "late"),
    );
    assert!(stale.is_empty());
    assert_eq!(session.chat_state(), ChatState::Processing);
    assert_eq!(session.history().len(), 0);

    // The real report still works, once; a repeat is stale.
    let done = session.turn_finished(&context(now), turn_id, answer(&history, &prompt, "hi"));
    assert_eq!(notified(&done, DisplayMessageKind::Companion), vec!["hi"]);
    let repeat = session.turn_finished(
        &context(now),
        turn_id,
        answer(&history, &prompt, "hi again"),
    );
    assert!(repeat.is_empty());
    assert_eq!(session.history().len(), 2);
}

#[test]
fn resetting_for_a_new_fortress_cancels_old_work_and_starts_new_operation_ids() {
    let now = Instant::now();
    let mut session = ChatSession::new();
    let (old_turn_id, old_prompt, old_history, old_cancel) = started_turn(&session.user_request(
        &context(now),
        "old".to_owned(),
        Some(NotificationId(1)),
    ))
    .unwrap();

    session.reset_for_fortress();
    let stale_effects = session.turn_finished(
        &context(now + Duration::from_secs(1)),
        old_turn_id,
        answer(&old_history, &old_prompt, "stale"),
    );
    let (new_turn_id, _, _, _) = started_turn(&session.user_request(
        &context(now + Duration::from_secs(1)),
        "new".to_owned(),
        Some(NotificationId(2)),
    ))
    .unwrap();

    assert_eq!(
        (
            old_cancel.is_cancelled(),
            stale_effects.is_empty(),
            new_turn_id,
            session.pending_request_count(),
        ),
        (true, true, old_turn_id + 1, 1)
    );
}

#[test]
fn should_start_knowledge_update_immediately_when_event_turns_are_enabled() {
    let now = Instant::now();
    let mut session = ChatSession::new();
    let effects =
        session.knowledge_update(&context(now), knowledge_update(), Some(NotificationId(1)));
    let (_, prompt, ..) = started_turn(&effects).expect("knowledge update starts a turn");
    assert_eq!(prompt.included_inputs, 1);
}

#[test]
fn should_include_queued_knowledge_with_player_request_when_event_turns_are_off() {
    let now = Instant::now();
    let mut session = ChatSession::new();
    let mut off = context(now);
    off.event_turns = false;
    assert!(started_turn(&session.knowledge_update(
        &off,
        knowledge_update(),
        Some(NotificationId(1))
    ))
    .is_none());
    assert_eq!(session.pending_report_count(), 1);
    let (_, prompt, ..) =
        started_turn(&session.user_request(&off, "question".to_owned(), Some(NotificationId(2))))
            .unwrap();
    assert_eq!(prompt.kind, crate::ai::PromptKind::UserRequest);
    assert_eq!(prompt.included_inputs, 2);
    assert_eq!(prompt.through, Some(NotificationId(2)));
}

#[test]
fn should_retain_both_player_and_automatic_inputs_when_a_mixed_turn_fails() {
    let mut ctx = context(Instant::now());
    ctx.event_turns = false;
    let mut session = ChatSession::new();
    session.urgent_announcement(&ctx, 20);
    session.knowledge_update(&ctx, knowledge_update(), Some(NotificationId(1)));
    let (id, prompt, _, _) =
        started_turn(&session.user_request(&ctx, "question".to_owned(), Some(NotificationId(2))))
            .unwrap();
    assert_eq!(prompt.included_inputs, 3);

    let effects = session.turn_finished(&ctx, id, Err(TurnError::Failed("failure".into())));
    assert_eq!(session.pending_request_count(), 1);
    assert_eq!(session.pending_report_count(), 2);
    assert_eq!(
        transitions(&effects),
        vec![(2, InputState::Processing, InputState::Pending)]
    );
}

#[test]
fn should_start_queued_knowledge_when_event_turns_are_enabled() {
    let now = Instant::now();
    let mut session = ChatSession::new();
    let mut ctx = context(now);
    ctx.event_turns = false;
    ctx.periodic_turns = false;
    session.knowledge_update(&ctx, knowledge_update(), Some(NotificationId(1)));
    ctx.event_turns = true;
    assert!(started_turn(&session.automatic_turns_changed(&ctx)).is_some());
}

#[test]
fn should_not_start_queued_knowledge_after_a_turn_when_event_turns_are_off() {
    let now = Instant::now();
    let mut session = ChatSession::new();
    let mut ctx = context(now);
    ctx.event_turns = false;
    let (id, prompt, history, _) =
        started_turn(&session.user_request(&ctx, "question".to_owned(), Some(NotificationId(1))))
            .unwrap();
    session.knowledge_update(&ctx, knowledge_update(), Some(NotificationId(2)));
    let effects = session.turn_finished(&ctx, id, answer(&history, &prompt, "answer"));
    assert!(started_turn(&effects).is_none());
    assert!(session.has_pending_knowledge_changes());
}

#[test]
fn should_keep_pending_knowledge_changes_available_during_an_in_flight_turn() {
    let now = Instant::now();
    let mut session = ChatSession::new();
    session.knowledge_update(&context(now), knowledge_update(), Some(NotificationId(1)));
    assert!(session
        .pending_knowledge_changes()
        .articles
        .contains_key("new-reference"));
}

#[test]
fn should_queue_knowledge_update_while_blocked() {
    let now = Instant::now();
    let mut session = ChatSession::new();
    let mut none = context(now);
    none.configuration = Ok(None);
    session.user_request(&none, "hello".to_owned(), Some(NotificationId(1))); // Blocks: no configuration.
    let effects =
        session.knowledge_update(&context(now), knowledge_update(), Some(NotificationId(2)));

    assert!(started_turn(&effects).is_none());
    assert_eq!(session.pending_report_count(), 1);
}

#[test]
fn should_start_check_in_without_reports_when_notification_arrives() {
    let now = Instant::now();
    let mut session = ChatSession::new();
    let ctx = context(now);
    let effects = session.periodic_check_due(&ctx, checkin(2));
    let (_, prompt, ..) = started_turn(&effects).expect("a running game gets a check");
    assert_eq!(prompt.kind.telemetry_source(), "periodic_check");
    assert!(!prompt.kind.is_user_interaction());
    assert_eq!(prompt.included_inputs, 1);
}

#[test]
fn should_not_check_in_when_disabled() {
    let now = Instant::now();
    let mut session = ChatSession::new();
    let mut off = context(now);
    off.periodic_turns = false;
    assert!(started_turn(&session.periodic_check_due(&off, checkin(2))).is_none());
    assert!(session.queue.is_empty());
}

#[test]
fn should_coalesce_missed_days_while_another_turn_is_in_flight() {
    let now = Instant::now();
    let ctx = context(now);
    let mut session = ChatSession::new();
    let (id, prompt, history, _) =
        started_turn(&session.user_request(&ctx, "question".to_owned(), Some(NotificationId(1))))
            .unwrap();
    session.periodic_check_due(&ctx, checkin(2));
    session.periodic_check_due(&ctx, checkin(3));
    assert!(
        matches!(session.queue.back(), Some(AiInput::PeriodicCheck { game_date }) if game_date == "00250-01-03F02:00:00")
    );
    let effects = session.turn_finished(&ctx, id, answer(&history, &prompt, "done"));
    let (_, prompt, _, _) = started_turn(&effects).unwrap();
    assert_eq!(prompt.kind, crate::ai::PromptKind::PeriodicCheck);
    assert_eq!(prompt.included_inputs, 1);
}

#[test]
fn should_discard_pending_check_in_when_disabled() {
    let now = Instant::now();
    let mut ctx = context(now);
    let mut session = ChatSession::new();
    session.automatic_turns_changed(&ctx);
    session.set_paused(&ctx, true);
    session.periodic_check_due(&ctx, checkin(2));
    ctx.periodic_turns = false;
    session.automatic_turns_changed(&ctx);
    assert!(session.queue.is_empty());
    ctx.periodic_turns = true;
    session.automatic_turns_changed(&ctx);
    session.set_paused(&ctx, false);
    assert!(session.queue.is_empty());
    assert!(started_turn(&session.periodic_check_due(&ctx, checkin(5))).is_some());
}

#[test]
fn should_discard_pending_check_in_after_a_fortress_change() {
    let now = Instant::now();
    let ctx = context(now);
    let mut session = ChatSession::new();
    session.set_paused(&ctx, true);
    session.periodic_check_due(&ctx, checkin(2));
    session.reset_for_fortress();
    assert!(session.queue.is_empty());
}

#[test]
fn should_suppress_no_comment_from_a_daily_check_in() {
    let now = Instant::now();
    let ctx = context(now);
    let mut session = ChatSession::new();
    let (id, prompt, history, _) =
        started_turn(&session.periodic_check_due(&ctx, checkin(2))).unwrap();
    let effects = session.turn_finished(&ctx, id, answer(&history, &prompt, "NO_COMMENT"));
    assert!(notified(&effects, DisplayMessageKind::Companion).is_empty());
    assert!(session.history().is_empty());
}

#[test]
fn should_coalesce_a_failed_in_flight_check_in_with_a_newer_pending_one() {
    let now = Instant::now();
    let ctx = context(now);
    let mut session = ChatSession::new();
    let (id, _, _, _) = started_turn(&session.periodic_check_due(&ctx, checkin(2))).unwrap();
    session.periodic_check_due(&ctx, checkin(3));
    session.turn_finished(&ctx, id, Err(TurnError::Failed("test".into())));
    assert_eq!(session.queue.len(), 1);
    assert!(
        matches!(session.queue.front(), Some(AiInput::PeriodicCheck { game_date }) if game_date == "00250-01-03F02:00:00")
    );
}

#[test]
fn should_preserve_a_new_check_in_when_an_older_check_in_succeeds() {
    let now = Instant::now();
    let ctx = context(now);
    let mut session = ChatSession::new();
    let (id, prompt, history, _) =
        started_turn(&session.periodic_check_due(&ctx, checkin(2))).unwrap();
    session.periodic_check_due(&ctx, checkin(3));
    let effects = session.turn_finished(&ctx, id, answer(&history, &prompt, "NO_COMMENT"));
    let (_, next, ..) = started_turn(&effects).expect("newer check-in remains due");
    assert_eq!(next.kind, crate::ai::PromptKind::PeriodicCheck);
    assert!(matches!(
        session.queue.front(),
        Some(AiInput::PeriodicCheck { game_date }) if game_date == "00250-01-03F02:00:00"
    ));
}

#[test]
fn should_discard_disabled_in_flight_check_in_if_it_fails_after_reenabling() {
    let now = Instant::now();
    let mut ctx = context(now);
    let mut session = ChatSession::new();
    session.automatic_turns_changed(&ctx);
    let (id, _, _, _) = started_turn(&session.periodic_check_due(&ctx, checkin(2))).unwrap();
    ctx.periodic_turns = false;
    session.automatic_turns_changed(&ctx);
    ctx.periodic_turns = true;
    session.automatic_turns_changed(&ctx);
    session.turn_finished(&ctx, id, Err(TurnError::Failed("test".into())));
    assert!(session.queue.is_empty());
}

#[test]
fn should_not_start_a_check_in_without_a_configuration() {
    let now = Instant::now();
    let mut ctx = context(now);
    ctx.configuration = Ok(None);
    let mut session = ChatSession::new();
    assert!(started_turn(&session.periodic_check_due(&ctx, checkin(2))).is_none());
    assert_eq!(session.chat_state(), ChatState::Idle);
    assert!(
        matches!(session.queue.front(), Some(AiInput::PeriodicCheck { game_date }) if game_date == "00250-01-02F02:00:00")
    );
    session.periodic_check_due(&ctx, checkin(3));
    assert_eq!(session.queue.len(), 1);
    assert!(
        matches!(session.queue.front(), Some(AiInput::PeriodicCheck { game_date }) if game_date == "00250-01-03F02:00:00")
    );
}

#[test]
fn a_no_comment_answer_to_an_automatic_turn_is_neither_shown_nor_remembered() {
    let now = Instant::now();
    let mut session = ChatSession::new();
    let effects =
        session.knowledge_update(&context(now), knowledge_update(), Some(NotificationId(1)));
    let (turn_id, prompt, history, _) = started_turn(&effects).unwrap();

    let effects = session.turn_finished(
        &context(now),
        turn_id,
        answer(&history, &prompt, "NO_COMMENT"),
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
    let mut session = ChatSession::new();
    let effects =
        session.knowledge_update(&context(now), knowledge_update(), Some(NotificationId(1)));
    let (turn_id, prompt, history, _) = started_turn(&effects).unwrap();
    let mut workspace =
        crate::notes::NoteWorkspace::new(Notes::default(), Arc::new(AtomicU64::new(1)));
    workspace.create("Remember this".to_owned()).unwrap();
    let mut output = answer(&history, &prompt, "NO_COMMENT").unwrap();
    output.notes = Some(workspace);
    let mut finish_context = context(now);
    finish_context.next_note_id = 2;

    let effects = session.turn_finished(&finish_context, turn_id, Ok(output));

    assert!(effects.iter().any(|effect| matches!(effect, ChatEffect::PersistChatState(state) if state.notes.find("n1").is_some())));
}

#[test]
fn should_discard_note_changes_when_a_cancelled_turn_returns_success() {
    use std::sync::{atomic::AtomicU64, Arc};
    let now = Instant::now();
    let mut session = ChatSession::new();
    let effects = session.startup_orientation(&context(now), "orientation".to_owned());
    let (turn_id, prompt, history, cancel) = started_turn(&effects).unwrap();
    let mut workspace =
        crate::notes::NoteWorkspace::new(Notes::default(), Arc::new(AtomicU64::new(1)));
    workspace.create("discard".to_owned()).unwrap();
    let mut output = answer(&history, &prompt, "done").unwrap();
    output.notes = Some(workspace);
    session.discard_unnotified_work();
    assert!(cancel.is_cancelled());
    let mut finish_context = context(now);
    finish_context.next_note_id = 2;

    session.turn_finished(&finish_context, turn_id, Ok(output));

    assert!(session.notes().find("n1").is_none());
}

#[test]
fn should_restore_history_without_migrating_diaries_and_persist_player_clearing() {
    let now = Instant::now();
    let mut session = ChatSession::new();
    let legacy = crate::notes::tests::from_records(vec![Note::new(
        "n5".to_owned(),
        "old diary".to_owned(),
        NoteSource::Companion,
    )
    .unwrap()])
    .unwrap();
    session
        .restore_chat_state(History::default(), legacy, None)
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
    let effects = session.forget_note(&ctx, crate::notes::FORT_HISTORY_ID.to_owned());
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
    let mut session = ChatSession::new();
    let effects = session.user_request(&context(now), "hello".to_owned(), Some(NotificationId(1)));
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
    let effects = session.turn_finished(&context(now), turn_id, Ok(output));
    assert!(effects.iter().any(|effect| matches!(effect, ChatEffect::PersistChatState(state) if state.notes.find(crate::notes::FORT_HISTORY_ID).unwrap().text() == "entry")));
    session
        .rollback(&context(now), NotificationId(1), String::new())
        .0
        .unwrap();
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
    let mut session = ChatSession::new();
    let effects = session.user_request(&context(now), "hello".to_owned(), Some(NotificationId(1)));
    let (turn_id, prompt, history, _) = started_turn(&effects).unwrap();
    let mut workspace =
        crate::notes::NoteWorkspace::new(Notes::default(), Arc::new(AtomicU64::new(1)));
    workspace.create("staged".to_owned()).unwrap();
    session.notes = crate::notes::tests::from_records(
        (2..=201)
            .map(|id| Note::new(format!("n{id}"), "player".to_owned(), NoteSource::Player).unwrap())
            .collect(),
    )
    .unwrap();
    let mut output = answer(&history, &prompt, "done").unwrap();
    output.notes = Some(workspace);
    let mut finish_context = context(now);
    finish_context.next_note_id = 202;

    session.turn_finished(&finish_context, turn_id, Ok(output));

    assert_eq!(session.pending_request_count(), 1);
    assert_eq!(session.history().len(), 0);
    assert!(session.notes().find("n1").is_none());
}

#[test]
fn should_restore_companion_notes_but_keep_player_notes_when_a_turn_is_rolled_back() {
    use std::sync::{atomic::AtomicU64, Arc};
    let now = Instant::now();
    let mut session = ChatSession::new();
    let effects = session.user_request(&context(now), "hello".to_owned(), Some(NotificationId(1)));
    let (turn_id, prompt, history, _) = started_turn(&effects).unwrap();
    let allocator = Arc::new(AtomicU64::new(1));
    let mut workspace = crate::notes::NoteWorkspace::new(Notes::default(), allocator);
    workspace.create("companion".to_owned()).unwrap();
    let mut player_context = context(now);
    player_context.next_note_id = 3;
    session.remember_note(&player_context, "n2".to_owned(), "player".to_owned());
    let mut output = answer(&history, &prompt, "done").unwrap();
    output.notes = Some(workspace);
    session.turn_finished(&player_context, turn_id, Ok(output));

    session
        .rollback(&player_context, NotificationId(1), String::new())
        .0
        .unwrap();

    assert!(session.notes().find("n1").is_none());
    assert!(session.notes().find("n2").is_some());
}

#[test]
fn an_automatic_answer_is_shown_with_a_beep_and_remembered() {
    let now = Instant::now();
    let mut session = ChatSession::new();
    let effects =
        session.knowledge_update(&context(now), knowledge_update(), Some(NotificationId(1)));
    let (turn_id, prompt, history, _) = started_turn(&effects).unwrap();

    let effects = session.turn_finished(
        &context(now),
        turn_id,
        answer(&history, &prompt, "A dwarf is in danger."),
    );

    let beeps: Vec<bool> = effects
        .iter()
        .filter_map(|e| match e {
            ChatEffect::Notify(m) if m.kind() == DisplayMessageKind::Companion => Some(m.beep()),
            _ => None,
        })
        .collect();
    assert_eq!(beeps, vec![true]);
    assert_eq!(session.history().len(), 2);
}

#[test]
fn only_changes_of_chat_state_are_published() {
    let now = Instant::now();
    let mut session = ChatSession::new();
    let mut off = context(now);
    off.event_turns = false;
    // Still idle: nothing to publish.
    assert!(published(&session.knowledge_update(
        &off,
        knowledge_update(),
        Some(NotificationId(1))
    ))
    .is_empty());
    assert!(published(&session.resume()).is_empty());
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
    let session = ChatSession::new();
    assert_eq!(session.rollback_floor(), None);
}

#[test]
fn the_rollback_floor_is_the_oldest_queued_input() {
    let now = Instant::now();
    let mut session = ChatSession::new();
    let mut context = context(now);
    // No configuration, so inputs stay queued instead of starting a turn.
    context.configuration = Ok(None);

    let effects = session.user_request(&context, "first".to_owned(), Some(NotificationId(1)));
    assert_eq!(session.rollback_floor(), Some(NotificationId(1)));
    assert_eq!(published_floors(&effects), vec![Some(NotificationId(1))]);

    // A second, newer input does not move the floor.
    let effects = session.user_request(&context, "second".to_owned(), Some(NotificationId(2)));
    assert_eq!(session.rollback_floor(), Some(NotificationId(1)));
    assert!(published_floors(&effects).is_empty());
}

#[test]
fn the_rollback_floor_moves_to_processing_inputs_while_a_turn_is_in_flight() {
    let now = Instant::now();
    let mut session = ChatSession::new();
    let effects = session.user_request(&context(now), "hello".to_owned(), Some(NotificationId(1)));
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
    let mut session = ChatSession::new();
    let effects = session.user_request(&context(now), "hello".to_owned(), Some(NotificationId(1)));
    let (turn_id, prompt, history, _) = started_turn(&effects).unwrap();

    let effects = session.turn_finished(&context(now), turn_id, answer(&history, &prompt, "hi"));

    // The turn is now a checkpoint, so its input is still eligible.
    assert_eq!(session.rollback_floor(), Some(NotificationId(1)));
    // The floor did not change, so it is not published again.
    assert!(published_floors(&effects).is_empty());
}

#[test]
fn the_rollback_floor_returns_to_a_failed_turns_inputs() {
    let now = Instant::now();
    let mut session = ChatSession::new();
    let effects = session.user_request(&context(now), "hello".to_owned(), Some(NotificationId(1)));
    let (turn_id, ..) = started_turn(&effects).unwrap();
    // Already the floor while in flight: failure does not move it.
    assert_eq!(session.rollback_floor(), Some(NotificationId(1)));

    let effects = session.turn_finished(
        &context(now),
        turn_id,
        Err(TurnError::Failed("boom".to_owned())),
    );

    assert_eq!(session.rollback_floor(), Some(NotificationId(1)));
    assert!(published_floors(&effects).is_empty());
}

fn truncated_from(effects: &[ChatEffect]) -> Option<NotificationId> {
    effects.iter().find_map(|effect| match effect {
        ChatEffect::TruncateLog(id) => Some(*id),
        _ => None,
    })
}

#[test]
fn rolling_back_to_a_committed_turn_restores_its_history_and_drops_later_work() {
    let now = Instant::now();
    let mut session = ChatSession::new();
    let effects = session.user_request(&context(now), "one".to_owned(), Some(NotificationId(1)));
    let (turn_id, prompt, history, _) = started_turn(&effects).unwrap();
    session.turn_finished(&context(now), turn_id, answer(&history, &prompt, "a"));

    let effects = session.user_request(&context(now), "two".to_owned(), Some(NotificationId(2)));
    let (turn_id, prompt, history, _) = started_turn(&effects).unwrap();
    session.turn_finished(&context(now), turn_id, answer(&history, &prompt, "b"));
    assert_eq!(session.history().len(), 4);

    let (reply, effects) = session.rollback(&context(now), NotificationId(1), "typed".to_owned());

    // History is back to before the first turn; both dropped requests are
    // recovered in order, ahead of what was already typed.
    assert_eq!(session.history().len(), 0);
    assert_eq!(truncated_from(&effects), Some(NotificationId(1)));
    assert_eq!(reply, Ok("one\n\n\ntwo\n\n\ntyped".to_owned()));
    assert_eq!(notified(&effects, DisplayMessageKind::Status).len(), 1);
    assert_eq!(session.rollback_floor(), None);
    assert_eq!(persisted(&effects), vec![session.history()]);
}

#[test]
fn rolling_back_into_the_in_flight_batch_cancels_the_turn_and_drops_the_queue() {
    let now = Instant::now();
    let mut session = ChatSession::new();
    let effects = session.user_request(&context(now), "one".to_owned(), Some(NotificationId(1)));
    let (_, _, _, cancel) = started_turn(&effects).unwrap();
    session.knowledge_update(&context(now), knowledge_update(), Some(NotificationId(2)));
    session.user_request(&context(now), "three".to_owned(), Some(NotificationId(3)));

    let (reply, effects) = session.rollback(&context(now), NotificationId(1), String::new());

    assert!(cancel.is_cancelled());
    assert_eq!(truncated_from(&effects), Some(NotificationId(1)));
    // Reports are not recovered; only the dropped requests appear.
    assert_eq!(reply, Ok("one\n\n\nthree".to_owned()));
    assert_eq!(session.chat_state(), ChatState::Idle);
    assert_eq!(session.pending_request_count(), 0);
    assert_eq!(session.pending_report_count(), 0);
}

#[test]
fn rolling_back_to_a_queued_input_leaves_the_in_flight_turn_alone() {
    let now = Instant::now();
    let mut session = ChatSession::new();
    let effects = session.user_request(&context(now), "one".to_owned(), Some(NotificationId(1)));
    let (_, _, _, cancel) = started_turn(&effects).unwrap();
    session.user_request(&context(now), "two".to_owned(), Some(NotificationId(2)));

    let (reply, effects) = session.rollback(&context(now), NotificationId(2), "typed".to_owned());

    assert!(!cancel.is_cancelled());
    assert_eq!(session.chat_state(), ChatState::Processing);
    assert_eq!(truncated_from(&effects), Some(NotificationId(2)));
    assert_eq!(reply, Ok("two\n\n\ntyped".to_owned()));
    // The in-flight input is untouched and is still the floor.
    assert_eq!(session.rollback_floor(), Some(NotificationId(1)));
    assert_eq!(session.pending_request_count(), 1);
}

#[test]
fn rolling_back_to_an_ineligible_target_errors_without_changing_anything() {
    let now = Instant::now();
    let mut session = ChatSession::new();
    let effects = session.user_request(&context(now), "one".to_owned(), Some(NotificationId(1)));
    let (turn_id, prompt, history, _) = started_turn(&effects).unwrap();
    session.turn_finished(&context(now), turn_id, answer(&history, &prompt, "a"));

    let (reply, effects) = session.rollback(&context(now), NotificationId(999), "typed".to_owned());

    assert!(reply.is_err());
    assert!(truncated_from(&effects).is_none());
    assert_eq!(session.history().len(), 2);
    assert_eq!(session.rollback_floor(), Some(NotificationId(1)));
}

#[test]
fn rolling_back_clears_a_block() {
    let now = Instant::now();
    let mut session = ChatSession::new();
    let mut context = context(now);
    context.configuration = Ok(None);
    session.user_request(&context, "one".to_owned(), Some(NotificationId(1)));
    assert_eq!(session.chat_state(), ChatState::Blocked);

    let (reply, effects) = session.rollback(&context, NotificationId(1), String::new());

    assert_eq!(session.chat_state(), ChatState::Idle);
    assert_eq!(truncated_from(&effects), Some(NotificationId(1)));
    assert_eq!(reply, Ok("one".to_owned()));
}

#[test]
fn should_report_ticks_since_the_last_prompt() {
    let now = Instant::now();
    let mut ctx = context(now);
    ctx.game = GameObservation {
        game_tick: Some(1_000),
        paused: Some(false),
        newest_mundane_id: None,
    };
    let mut session = ChatSession::new();
    let effects = session.user_request(&ctx, "one".to_owned(), Some(NotificationId(1)));
    let (turn_id, prompt, history, _) = started_turn(&effects).unwrap();
    assert!(prompt
        .content()
        .starts_with(&game_state_line("no previous prompt", "no", "no", "no")));
    let effects = session.turn_finished(&ctx, turn_id, answer(&history, &prompt, "a"));
    assert!(effects.iter().any(|effect| matches!(
        effect,
        ChatEffect::PersistChatState(state) if state.last_prompt_game_tick == Some(1_000)
    )));

    ctx.game.game_tick = Some(4_600);
    let effects = session.user_request(&ctx, "two".to_owned(), Some(NotificationId(2)));
    let (_, prompt, _, _) = started_turn(&effects).unwrap();
    assert!(prompt.content().starts_with(&game_state_line(
        "3600 game ticks since the last prompt",
        "no",
        "no",
        "no"
    )));
}

#[test]
fn should_report_unprocessed_announcements_until_the_model_processes_them() {
    let now = Instant::now();
    let mut ctx = context(now);
    ctx.event_turns = false;
    ctx.game = GameObservation {
        game_tick: Some(10),
        paused: Some(true),
        newest_mundane_id: Some(7),
    };
    let mut session = ChatSession::new();
    session.urgent_announcement(&ctx, 42);
    let effects = session.user_request(&ctx, "what changed?".to_owned(), Some(NotificationId(1)));
    let (turn_id, prompt, history, _) = started_turn(&effects).unwrap();
    assert!(prompt.content().starts_with(&game_state_line(
        "no previous prompt",
        "yes",
        "yes",
        "yes"
    )));

    let mut output = answer(&history, &prompt, "done").unwrap();
    output
        .announcement_progress
        .push(crate::ai::AnnouncementProgress {
            urgent: true,
            highest_id: Some(42),
        });
    output
        .announcement_progress
        .push(crate::ai::AnnouncementProgress {
            urgent: false,
            highest_id: Some(7),
        });
    session.turn_finished(&ctx, turn_id, Ok(output));

    ctx.game = GameObservation {
        game_tick: Some(20),
        paused: Some(false),
        newest_mundane_id: Some(7),
    };
    let effects = session.user_request(&ctx, "again".to_owned(), Some(NotificationId(2)));
    let (_, prompt, _, _) = started_turn(&effects).unwrap();
    assert!(prompt.content().starts_with(&game_state_line(
        "10 game ticks since the last prompt",
        "no",
        "no",
        "no"
    )));
}

#[test]
fn should_restore_the_last_prompt_tick_for_ticks_since_last_prompt() {
    let now = Instant::now();
    let mut session = ChatSession::new();
    session
        .restore_chat_state(History::default(), Notes::default(), Some(2_000))
        .unwrap();
    let mut ctx = context(now);
    ctx.game = GameObservation {
        game_tick: Some(3_250),
        paused: Some(false),
        newest_mundane_id: None,
    };

    let effects = session.user_request(&ctx, "continue".to_owned(), Some(NotificationId(1)));
    let (_, prompt, _, _) = started_turn(&effects).unwrap();

    assert!(prompt.content().starts_with(&game_state_line(
        "1250 game ticks since the last prompt",
        "no",
        "no",
        "no"
    )));
}

#[test]
fn a_rollback_note_is_sent_once_on_the_next_turn() {
    let now = Instant::now();
    let mut session = ChatSession::new();
    let effects = session.user_request(&context(now), "one".to_owned(), Some(NotificationId(1)));
    let (turn_id, prompt, history, _) = started_turn(&effects).unwrap();
    session.turn_finished(&context(now), turn_id, answer(&history, &prompt, "a"));
    session
        .rollback(&context(now), NotificationId(1), String::new())
        .0
        .unwrap();

    // The first turn after the rollback carries the note.
    let effects = session.user_request(&context(now), "two".to_owned(), Some(NotificationId(2)));
    let (turn_id, prompt, history, _) = started_turn(&effects).unwrap();
    assert!(prompt.included_rollback_note);
    session.turn_finished(&context(now), turn_id, answer(&history, &prompt, "b"));

    // The next one does not.
    let effects = session.user_request(&context(now), "three".to_owned(), Some(NotificationId(3)));
    let (_, prompt, _, _) = started_turn(&effects).unwrap();
    assert!(!prompt.included_rollback_note);
}

#[test]
fn restored_history_does_not_add_a_restoration_note_to_the_next_turn() {
    let now = Instant::now();
    let mut session = ChatSession::new();
    session
        .restore_chat_state(
            History::with_test_summary("Durable strategy.", &History::default()),
            Notes::default(),
            None,
        )
        .unwrap();

    let effects = session.user_request(&context(now), "one".to_owned(), Some(NotificationId(1)));
    let (_, prompt, _, _) = started_turn(&effects).unwrap();
    assert!(!prompt.content().contains("restored"));
    assert!(!prompt.content().contains("00250-01-01F00:00:00"));
    assert!(!prompt.content().contains("Note:"));
}

#[test]
fn only_the_newest_fifty_turns_can_be_rolled_back() {
    let now = Instant::now();
    let mut session = ChatSession::new();
    for id in 1..=MAX_TURN_RECORDS as u64 + 1 {
        let effects =
            session.user_request(&context(now), format!("m{id}"), Some(NotificationId(id)));
        complete_pending_work(&mut session, now, effects);
    }

    // The oldest turn was evicted, so the floor moved to the second oldest and
    // the first input is no longer eligible.
    assert_eq!(session.rollback_floor(), Some(NotificationId(2)));
    let (reply, _) = session.rollback(&context(now), NotificationId(1), String::new());
    assert!(reply.is_err());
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

/// Completes turns until `session` needs to compact before the next turn.
fn drive_past_compaction_threshold(session: &mut ChatSession, now: Instant) {
    for id in 1..=((MAX_HISTORY_MESSAGES as u64 / 2) + 1) {
        let effects =
            session.user_request(&context(now), format!("m{id}"), Some(NotificationId(id)));
        let (turn_id, prompt, history, _) =
            started_turn(&effects).expect("a turn starts before the threshold");
        session.turn_finished(&context(now), turn_id, answer(&history, &prompt, "ok"));
    }
    assert!(should_compact(session.history(), &configuration()));
}

#[test]
fn should_cancel_compaction_and_retry_when_resuming() {
    let now = Instant::now();
    let ctx = context(now);
    let mut session = ChatSession::new();
    drive_past_compaction_threshold(&mut session, now);
    let (id, history, cancel) = started_compaction(&session.user_request(
        &ctx,
        "pending".to_owned(),
        Some(NotificationId(901)),
    ))
    .unwrap();
    session.set_paused(&ctx, true);
    assert!(cancel.is_cancelled());
    session.compaction_finished(&ctx, id, compacted("stale", &history));
    assert_ne!(session.history().summary(), "stale");
    assert!(started_compaction(&session.set_paused(&ctx, false)).is_some());
}

#[test]
fn should_preserve_periodic_source_when_compaction_gates_report_processing() {
    let now = Instant::now();
    let ctx = context(now);
    let mut session = ChatSession::new();
    drive_past_compaction_threshold(&mut session, now);
    let mut off = ctx.clone();
    off.event_turns = false;
    session.knowledge_update(&off, knowledge_update(), Some(NotificationId(901)));
    let (id, _, _) = started_compaction(&session.periodic_check_due(&ctx, checkin(2))).unwrap();
    let effects = session.compaction_finished(&ctx, id, compacted("summary", &History::default()));
    let (_, prompt, ..) = started_turn(&effects).unwrap();
    assert_eq!(prompt.kind.telemetry_source(), "periodic_check");
    assert!(!prompt.kind.is_user_interaction());
    assert_eq!(prompt.included_inputs, 2);
}

#[test]
fn should_not_start_a_check_in_after_it_is_disabled_during_compaction() {
    let now = Instant::now();
    let mut ctx = context(now);
    let mut session = ChatSession::new();
    session.automatic_turns_changed(&ctx);
    drive_past_compaction_threshold(&mut session, now);
    let (id, _, _) = started_compaction(&session.periodic_check_due(&ctx, checkin(2))).unwrap();
    ctx.periodic_turns = false;
    session.automatic_turns_changed(&ctx);
    let effects = session.compaction_finished(&ctx, id, compacted("summary", &History::default()));
    assert!(started_turn(&effects).is_none());
    assert!(session.queue.is_empty());
}

#[test]
fn should_not_start_urgent_announcements_after_compaction_when_event_turns_are_disabled() {
    let now = Instant::now();
    let mut ctx = context(now);
    ctx.event_turns = false;
    let mut session = ChatSession::new();
    session.automatic_turns_changed(&ctx);
    drive_past_compaction_threshold(&mut session, now);
    let (id, _, _) = started_compaction(&session.periodic_check_due(&ctx, checkin(2))).unwrap();
    ctx.periodic_turns = false;
    session.automatic_turns_changed(&ctx);
    session.urgent_announcement(&ctx, 20);
    let effects = session.compaction_finished(&ctx, id, compacted("summary", &History::default()));
    assert!(started_turn(&effects).is_none());
    assert_eq!(session.pending_urgent_announcement_id(), Some(20));
}

/// Completes whatever work the effects start — a turn or a compaction — until
/// nothing more is pending, as the real worker would.
fn complete_pending_work(session: &mut ChatSession, now: Instant, mut effects: Vec<ChatEffect>) {
    loop {
        if let Some((turn_id, prompt, history, _)) = started_turn(&effects) {
            effects =
                session.turn_finished(&context(now), turn_id, answer(&history, &prompt, "ok"));
            continue;
        }
        if let Some((compaction_id, history, _)) = started_compaction(&effects) {
            effects = session.compaction_finished(
                &context(now),
                compaction_id,
                compacted("running summary", &history),
            );
            continue;
        }
        break;
    }
}

#[test]
fn a_large_history_triggers_compaction_before_the_next_turn() {
    let now = Instant::now();
    let mut session = ChatSession::new();
    // Complete turns up to the message limit: exactly 20 messages, so no
    // compaction is needed yet even though the verbatim window is smaller.
    for id in 1..=(MAX_HISTORY_MESSAGES as u64 / 2) {
        let effects =
            session.user_request(&context(now), format!("m{id}"), Some(NotificationId(id)));
        let (turn_id, prompt, history, _) = started_turn(&effects).expect("a turn starts");
        session.turn_finished(&context(now), turn_id, answer(&history, &prompt, "ok"));
    }
    assert_eq!(session.history().len(), MAX_HISTORY_MESSAGES);
    assert!(!should_compact(session.history(), &configuration()));

    // One more turn pushes the history past the limit.
    let effects =
        session.user_request(&context(now), "extra".to_owned(), Some(NotificationId(900)));
    let (turn_id, prompt, history, _) = started_turn(&effects).unwrap();
    session.turn_finished(&context(now), turn_id, answer(&history, &prompt, "ok"));
    assert!(should_compact(session.history(), &configuration()));

    // The next input compacts first; its turn waits for the result.
    let effects = session.user_request(&context(now), "next".to_owned(), Some(NotificationId(901)));
    let (compaction_id, _, _) = started_compaction(&effects).expect("compaction starts");
    assert!(started_turn(&effects).is_none());
    assert_eq!(session.pending_request_count(), 1);

    let current = session.history().clone();
    let effects = session.compaction_finished(
        &context(now),
        compaction_id,
        compacted("running summary", &current),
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
    let mut seed_session = ChatSession::new();
    let effects =
        seed_session.user_request(&context, large_text.to_owned(), Some(NotificationId(1)));
    let (_, prompt, history, _) = started_turn(&effects).unwrap();
    let history = crate::ai::history_after_turn(&history, &prompt, "seed");
    assert!(!history_exceeds_snapshot_budget(&history));

    let mut session = ChatSession::new();
    session
        .restore_chat_state(history, Notes::default(), None)
        .unwrap();
    session.restore_announcement_progress(Some(5), None);
    let effects = session.user_request(&context, large_text.to_owned(), Some(NotificationId(2)));
    let (turn_id, prompt, history, _) = started_turn(&effects).unwrap();
    let mut output = answer(&history, &prompt, "done").unwrap();
    output
        .announcement_progress
        .push(crate::ai::AnnouncementProgress {
            urgent: true,
            highest_id: Some(10),
        });
    let effects = session.turn_finished(&context, turn_id, Ok(output));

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
        .to_snapshot_json("00250-01-01F00:00:00")
        .is_err());
}

#[test]
fn a_stale_successful_save_updates_the_cursor_baseline_without_reverting_newer_progress() {
    let now = Instant::now();
    let ctx = context(now);
    let mut session = ChatSession::new();
    session.restore_announcement_progress(Some(5), None);

    let (first_turn, prompt, history, _) =
        started_turn(&session.user_request(&ctx, "first".to_owned(), Some(NotificationId(1))))
            .unwrap();
    let mut first_output = answer(&history, &prompt, "first answer").unwrap();
    first_output
        .announcement_progress
        .push(crate::ai::AnnouncementProgress {
            urgent: true,
            highest_id: Some(10),
        });
    let first_effects = session.turn_finished(&ctx, first_turn, Ok(first_output));
    let first_saved_state = first_effects
        .iter()
        .find_map(|effect| match effect {
            ChatEffect::PersistChatState(state) => Some(state.clone()),
            _ => None,
        })
        .expect("the first turn saves its progress");

    let (second_turn, prompt, history, _) =
        started_turn(&session.user_request(&ctx, "second".to_owned(), Some(NotificationId(2))))
            .unwrap();
    let mut second_output = answer(&history, &prompt, "second answer").unwrap();
    second_output
        .announcement_progress
        .push(crate::ai::AnnouncementProgress {
            urgent: true,
            highest_id: Some(20),
        });
    session.turn_finished(&ctx, second_turn, Ok(second_output));

    session.chat_state_saved(first_saved_state, true);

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
    let mut session = ChatSession::new();
    drive_past_compaction_threshold(&mut session, now);
    let before = session.history().clone();

    let effects = session.user_request(&context(now), "next".to_owned(), Some(NotificationId(500)));
    let (compaction_id, _, _) = started_compaction(&effects).expect("compaction starts");

    let effects =
        session.compaction_finished(&context(now), compaction_id, compacted("SUMMARY", &before));

    assert_eq!(session.history().summary(), "SUMMARY");
    assert_eq!(session.history().len(), COMPACTION_KEEP_RECENT_MESSAGES);
    assert!(started_turn(&effects).is_some());
    assert_eq!(notified(&effects, DisplayMessageKind::Status).len(), 1);
    assert_eq!(persisted(&effects), vec![session.history()]);
}

#[test]
fn a_successful_compaction_should_allow_two_growing_turns_before_soft_compaction_again() {
    let now = Instant::now();
    let mut session = ChatSession::new();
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
        let first_prompt = build_prompt(&candidate, &first_queue, &configuration, false).unwrap();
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

    let effects = session.user_request(&context, "next".to_owned(), Some(NotificationId(500)));
    let (compaction_id, _, _) = started_compaction(&effects).expect("compaction starts");
    let effects =
        session.compaction_finished(&context, compaction_id, compacted(&summary, &before));
    let (turn_id, prompt, history, _) =
        started_turn(&effects).expect("the first normal turn is allowed after compaction");
    session.turn_finished(&context, turn_id, answer(&history, &prompt, "answer"));
    assert!(should_compact(session.history(), &configuration));

    let effects = session.user_request(
        &context,
        "after cooldown".to_owned(),
        Some(NotificationId(501)),
    );
    let (turn_id, prompt, history, _) =
        started_turn(&effects).expect("the second growing turn is still allowed");
    session.turn_finished(
        &context,
        turn_id,
        answer(&history, &prompt, "second answer"),
    );

    let effects = session.user_request(
        &context,
        "compaction due".to_owned(),
        Some(NotificationId(502)),
    );
    assert!(started_compaction(&effects).is_some());
    assert!(started_turn(&effects).is_none());
}

#[test]
fn hard_limit_should_override_cooldown_even_without_older_messages() {
    let now = Instant::now();
    let mut session = ChatSession::new();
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
            None,
        )
        .unwrap();

    let effects = session.user_request(
        &context,
        "summarize again".to_owned(),
        Some(NotificationId(500)),
    );

    assert!(started_compaction(&effects).is_some());
    assert!(started_turn(&effects).is_none());
}

#[test]
fn history_compaction_is_reported_as_processing() {
    let now = Instant::now();
    let mut session = ChatSession::new();
    drive_past_compaction_threshold(&mut session, now);

    let effects = session.user_request(&context(now), "next".to_owned(), Some(NotificationId(500)));
    let (compaction_id, history, _) = started_compaction(&effects).unwrap();
    assert_eq!(published(&effects), vec![ChatState::Processing]);
    assert_eq!(session.chat_state(), ChatState::Processing);

    let effects =
        session.compaction_finished(&context(now), compaction_id, compacted("summary", &history));
    let (turn_id, prompt, history, _) = started_turn(&effects).unwrap();
    assert!(published(&effects).is_empty());
    assert_eq!(session.chat_state(), ChatState::Processing);

    let effects = session.turn_finished(&context(now), turn_id, answer(&history, &prompt, "ok"));
    assert_eq!(published(&effects), vec![ChatState::Idle]);
    assert_eq!(session.chat_state(), ChatState::Idle);
}

#[test]
fn a_failed_compaction_blocks_without_changing_history() {
    let now = Instant::now();
    let mut session = ChatSession::new();
    drive_past_compaction_threshold(&mut session, now);
    let before = session.history().clone();

    let effects = session.user_request(&context(now), "next".to_owned(), Some(NotificationId(500)));
    let (compaction_id, _, _) = started_compaction(&effects).unwrap();

    let effects = session.compaction_finished(
        &context(now),
        compaction_id,
        Err(TurnError::Failed("boom".to_owned())),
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
    let mut session = ChatSession::new();
    drive_past_compaction_threshold(&mut session, now);
    let before = session.history().clone();

    let effects = session.user_request(&context(now), "next".to_owned(), Some(NotificationId(500)));
    let (compaction_id, _, _) = started_compaction(&effects).unwrap();

    session.compaction_finished(&context(now), compaction_id, Err(TurnError::Cancelled));

    assert_eq!(session.chat_state(), ChatState::Idle);
    assert_eq!(session.history().summary(), before.summary());
    assert_eq!(session.history().len(), before.len());
}

#[test]
fn a_stale_compaction_result_is_ignored() {
    let now = Instant::now();
    let mut session = ChatSession::new();
    drive_past_compaction_threshold(&mut session, now);
    let before = session.history().clone();

    let effects = session.user_request(&context(now), "next".to_owned(), Some(NotificationId(500)));
    let (compaction_id, _, _) = started_compaction(&effects).unwrap();

    // A rollback cancels the compaction and restores older history.
    session
        .rollback(&context(now), NotificationId(1), String::new())
        .0
        .unwrap();
    let restored = session.history().clone();
    assert_eq!(restored.len(), 0);

    // The late result must not be applied.
    session.compaction_finished(&context(now), compaction_id, compacted("STALE", &before));

    assert_eq!(session.history().summary(), restored.summary());
    assert_ne!(session.history().summary(), "STALE");
    assert_eq!(session.history().len(), restored.len());
}

#[test]
fn rollback_cancels_in_flight_compaction() {
    let now = Instant::now();
    let mut session = ChatSession::new();
    drive_past_compaction_threshold(&mut session, now);

    let effects = session.user_request(&context(now), "next".to_owned(), Some(NotificationId(500)));
    let (_, _, cancel) = started_compaction(&effects).unwrap();
    assert!(!cancel.is_cancelled());

    session
        .rollback(&context(now), NotificationId(1), String::new())
        .0
        .unwrap();

    assert!(cancel.is_cancelled());
}
