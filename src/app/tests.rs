use super::worker::INTERACTIVE_BURST_LIMIT;
use super::*;
use crate::notifications::{HistoryEvent, NotificationId};
use tokio::sync::broadcast;
use tokio::time::Instant;

#[test]
fn should_format_nested_tool_results_as_yaml() {
    let json = r#"{"nested":{"values":[1,true,null,"true"]},"text":"a: b"}"#;
    let yaml = format_tool_result(json).unwrap();
    assert!(!yaml.trim_start().starts_with('{'));
    let actual: serde_json::Value = serde_yaml_ng::from_str(&yaml).unwrap();
    assert_eq!(
        actual,
        serde_json::from_str::<serde_json::Value>(json).unwrap()
    );
}

#[test]
fn should_report_invalid_json_when_formatting_tool_results() {
    assert!(format_tool_result("{invalid")
        .unwrap_err()
        .contains("invalid JSON"));
}

#[tokio::test]
async fn should_display_tool_call_output_as_yaml_while_paused() {
    let app = new_for_test();
    app.set_paused(true);
    app.submit_user_input("/call nonexistent".into()).unwrap();
    let worker = tokio::spawn(app.clone().run_companion_worker());
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if app
                .history
                .subscribe_from(None)
                .backlog
                .iter()
                .any(|(_, message)| {
                    message
                        .explicit_text()
                        .starts_with("Tool nonexistent result:\nerror:")
                })
            {
                break;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("tool result should be displayed while paused");
    worker.abort();
    assert_eq!(app.pending_user_message_count(), 0);
}

pub(crate) fn new_for_test() -> Arc<CompanionApp> {
    new_for_test_with_mode(false)
}

pub(crate) fn new_for_test_with_mode(read_only: bool) -> Arc<CompanionApp> {
    let history = NotificationHistory::new();
    let mut configurations = ai_config::ConfigurationRepository::in_memory();
    let mut settings = crate::settings::SettingsRepository::in_memory();
    // Existing behavioral tests predate spending enforcement and use unpriced
    // test profiles. Budget-specific tests enable enforcement explicitly.
    let _ = settings.set_budget_enforcement_enabled(false);
    if read_only {
        configurations.set_read_only();
        settings.set_read_only();
    }
    let knowledge =
        Arc::new(crate::knowledge::KnowledgeBase::load(None).expect("Invalid bundled knowledge"));
    let app = CompanionApp::with_config_channels_and_knowledge(
        configurations,
        history,
        knowledge,
        settings,
        read_only,
    );
    app.set_budget_for_test(0.0);
    app
}

#[tokio::test]
async fn should_not_advance_announcement_cursors_when_a_chat_command_calls_an_announcement_tool() {
    let app = new_for_test();
    app.session
        .lock()
        .unwrap()
        .restore_announcement_progress(Some(11), Some(5));

    run_chat_command(
        &app,
        chat_commands::ChatCommand::parse("/call get_next_urgent_announcements").unwrap(),
    )
    .await;

    assert_eq!(
        app.session
            .lock()
            .unwrap()
            .processed_urgent_announcement_id(),
        Some(11)
    );
}

#[tokio::test]
async fn should_disable_automatic_turns_and_note_commands_in_read_only_mode() {
    let app = new_for_test_with_mode(true);
    app.event_turns.store(true, Ordering::Relaxed);
    app.periodic_turns.store(true, Ordering::Relaxed);
    assert!(!app.event_turns_enabled());
    assert!(!app.periodic_turns_enabled());
    run_chat_command(
        &app,
        chat_commands::ChatCommand::parse("/remember test").unwrap(),
    )
    .await;
    assert!(app
        .history
        .subscribe_from(None)
        .backlog
        .iter()
        .any(|(_, message)| message
            .explicit_text()
            .contains("Notes cannot be saved in read-only mode.")));
}

pub(crate) fn load_fortress_for_test(app: &Arc<CompanionApp>, snapshot: LifecycleSnapshot) {
    app.update_lifecycle_snapshot(snapshot);
}

fn set_event_turns(app: &Arc<CompanionApp>, enabled: bool) {
    if app.event_turns.swap(enabled, Ordering::Relaxed) != enabled {
        app.dispatch(|session, context| session.automatic_turns_changed(context));
    }
}

async fn test_recv_event(app: &CompanionApp) -> Option<ExternalEvent> {
    let mut interactive = app.interactive_event_receiver.lock().unwrap().take()?;
    let mut normal = app.normal_event_receiver.lock().unwrap().take()?;
    let mut lifecycle = app.lifecycle_event_receiver.lock().unwrap().take()?;
    let lifecycle_open = !lifecycle.is_closed();
    let event = tokio::select! {
        biased;
        item = lifecycle.recv(), if lifecycle_open => {
            if let Some(item) = item {
                Some(item)
            } else {
                normal.recv().await
            }
        },
        item = interactive.recv() => item,
        item = normal.recv() => item,
    };
    *app.interactive_event_receiver.lock().unwrap() = Some(interactive);
    *app.normal_event_receiver.lock().unwrap() = Some(normal);
    *app.lifecycle_event_receiver.lock().unwrap() = Some(lifecycle);
    event
}

fn test_try_recv_event(app: &CompanionApp) -> Result<ExternalEvent, mpsc::error::TryRecvError> {
    let mut interactive = app
        .interactive_event_receiver
        .lock()
        .unwrap()
        .take()
        .ok_or(mpsc::error::TryRecvError::Empty)?;
    let mut normal = app
        .normal_event_receiver
        .lock()
        .unwrap()
        .take()
        .ok_or(mpsc::error::TryRecvError::Empty)?;
    let mut lifecycle = app
        .lifecycle_event_receiver
        .lock()
        .unwrap()
        .take()
        .ok_or(mpsc::error::TryRecvError::Empty)?;
    let event = match lifecycle.try_recv() {
        Ok(event) => Ok(event),
        Err(mpsc::error::TryRecvError::Empty) => match interactive.try_recv() {
            Err(mpsc::error::TryRecvError::Empty) => normal.try_recv(),
            result => result,
        },
        Err(error) => Err(error),
    };
    *app.interactive_event_receiver.lock().unwrap() = Some(interactive);
    *app.normal_event_receiver.lock().unwrap() = Some(normal);
    *app.lifecycle_event_receiver.lock().unwrap() = Some(lifecycle);
    event
}

pub(crate) fn test_pending_event_count(app: &CompanionApp) -> usize {
    let interactive = app.interactive_event_receiver.lock().unwrap();
    let normal = app.normal_event_receiver.lock().unwrap();
    let lifecycle = app.lifecycle_event_receiver.lock().unwrap();
    interactive.as_ref().map_or(0, mpsc::Receiver::len)
        + normal.as_ref().map_or(0, mpsc::Receiver::len)
        + lifecycle.as_ref().map_or(0, mpsc::UnboundedReceiver::len)
}

/// Waits for the next new message (skipping state-change and reset events)
/// and returns its id and contents.
async fn recv_added(
    notifications: &mut broadcast::Receiver<HistoryEvent>,
) -> (u64, DisplayMessage) {
    loop {
        if let HistoryEvent::Added(id, message) = notifications.recv().await.unwrap() {
            return (id, message);
        }
    }
}

// Find next new message of a specific kind in the notifications stream.
async fn recv_kind(
    notifications: &mut broadcast::Receiver<HistoryEvent>,
    kind: DisplayMessageKind,
) -> DisplayMessage {
    loop {
        let (_, message) = recv_added(notifications).await;
        if message.kind() == kind {
            return message;
        }
    }
}

#[test]
fn should_initialize_a_legacy_knowledge_baseline_without_changing_saved_chat_date() {
    let knowledge = crate::knowledge::KnowledgeBase::load(None).unwrap();
    let original = ai::History::with_test_summary("Preserved", &ai::History::default())
        .to_snapshot_json("00250-01-01F00:00:00")
        .unwrap();
    let (prepared, needs_save) =
        prepare_knowledge_baseline(Some(original), "00250-02-01F00:00:00", &knowledge).unwrap();
    let (state, saved_date) = ai::PersistedChatState::from_snapshot_json(&prepared.state).unwrap();
    assert!(needs_save);
    assert!(!prepared.newly_initialized);
    assert_eq!(saved_date, "00250-01-01F00:00:00");
    assert_eq!(state.history.summary(), "Preserved");
    assert_eq!(
        state.knowledge_versions,
        Some(knowledge.versions().unwrap())
    );
    assert!(
        !prepare_knowledge_baseline(Some(prepared.state), "00250-02-01F00:00:00", &knowledge)
            .unwrap()
            .1
    );
}

#[test]
fn should_read_the_recorded_save_time_when_preparing_a_knowledge_baseline() {
    let knowledge = crate::knowledge::KnowledgeBase::load(None).unwrap();
    let original = ai::History::with_test_summary("Preserved", &ai::History::default())
        .to_snapshot_json("00250-01-01F00:00:00")
        .unwrap()
        .replacen('{', r#"{"saved_at":"2026-12-30T21:14:00Z","#, 1);

    let (prepared, _) =
        prepare_knowledge_baseline(Some(original), "00250-02-01F00:00:00", &knowledge).unwrap();

    assert_eq!(
        prepared.saved_at,
        Some(local_time_from_utc("2026-12-30T21:14:00Z"))
    );
}

#[tokio::test]
async fn should_publish_cumulative_expenditure_updates_across_fortress_changes() {
    let path = std::env::temp_dir().join(format!(
        "dfcompanion-app-budget-watch-{}/dfcompanion-budget.json",
        rand::random::<u64>()
    ));
    let app = new_for_test();
    app.use_budget_file_for_test(path.clone()).unwrap();
    let mut changes = app.subscribe_budget_status();
    app.record_budget_spend(0.0234).await.unwrap();

    assert_eq!(changes.borrow_and_update().expenditure, 0.0234);
    app.update_lifecycle(true, true, Some("First".into()), Some("a".into()));
    app.update_lifecycle(false, false, None, None);
    app.update_lifecycle(true, true, Some("Second".into()), Some("b".into()));
    assert_eq!(app.budget_status().expenditure, 0.0234);
    std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
}

pub(crate) fn create_profile_with_pricing(
    app: &Arc<CompanionApp>,
    name: &str,
    pricing: crate::ai_config::ModelPricing,
) -> ai_config::AiConfiguration {
    let profile = app
        .ai
        .configurations
        .create(
            name,
            genai::adapter::AdapterKind::OpenAI,
            "priced-model",
            "http://localhost/",
            "Test Persona.",
        )
        .unwrap();
    app.ai
        .configurations
        .update_model_settings(
            &profile.id,
            crate::ai_config::ModelSettingsInput {
                name: &profile.name,
                model_id: &profile.model_id,
                token_budget: profile.token_budget(),
                reasoning_mode: profile.reasoning_mode,
                pricing,
            },
        )
        .unwrap();
    app.ai.configurations.try_get(&profile.id).unwrap().unwrap()
}

pub(crate) fn complete_pricing() -> crate::ai_config::ModelPricing {
    crate::ai_config::ModelPricing {
        input_per_million: Some(3.0),
        cached_input_per_million: Some(0.3),
        output_per_million: Some(15.0),
    }
}

pub(crate) fn enable_budget(app: &Arc<CompanionApp>, limit: f64, expenditure: f64) {
    app.settings.set_budget_enforcement_enabled(true).unwrap();
    app.settings.set_spending_limit(limit).unwrap();
    app.set_budget_for_test(expenditure);
}

#[test]
fn should_compare_estimated_expenditure_with_the_spending_limit_inclusively() {
    let app = new_for_test();
    let profile = create_profile_with_pricing(&app, "Priced", complete_pricing());
    app.ai.configurations.set_active(Some(&profile.id)).unwrap();
    app.settings.set_budget_enforcement_enabled(true).unwrap();
    app.settings.set_spending_limit(2.0).unwrap();

    app.set_budget_for_test(1.99);
    assert_eq!(app.current_budget_violation(), None);
    app.set_budget_for_test(2.0);
    assert!(matches!(
        app.current_budget_violation(),
        Some(crate::budget::BudgetViolation::LimitReached { .. })
    ));
    app.set_budget_for_test(2.01);
    assert!(matches!(
        app.current_budget_violation(),
        Some(crate::budget::BudgetViolation::LimitReached { .. })
    ));
}

#[test]
fn budget_pause_notifications_distinguish_pause_outcomes_without_changing_block_text() {
    let (kind, paused) = budget_pause_notification(Ok(true));
    assert_eq!(kind, DisplayMessageKind::Status);
    assert!(paused.contains("Dwarf Fortress paused because the spending safeguard"));

    let (kind, already_paused) = budget_pause_notification(Ok(false));
    assert_eq!(kind, DisplayMessageKind::Status);
    assert!(already_paused.contains("was already paused"));

    let (kind, failed) = budget_pause_notification(Err("DFHack offline".into()));
    assert_eq!(kind, DisplayMessageKind::Warning);
    assert!(failed.contains("could not pause Dwarf Fortress for the spending safeguard"));
    assert!(failed.contains("DFHack offline"));

    assert!(blocked_warning_message("AI request failed.", Ok(true))
        .contains("because AI processing is blocked"));
}

#[tokio::test]
async fn should_not_pause_the_game_for_a_safeguard_violation_by_default() {
    let app = new_for_test();
    let profile =
        create_profile_with_pricing(&app, "Unpriced", crate::ai_config::ModelPricing::default());
    app.ai.configurations.set_active(Some(&profile.id)).unwrap();
    enable_budget(&app, 2.0, 0.0);
    app.update_lifecycle(true, true, Some("Fortress".into()), Some("a".into()));
    let mut notifications = app.history.subscribe_from(None).receiver;

    app.enforce_budget_policy();

    let warning = tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            let (_, message) = recv_added(&mut notifications).await;
            if message.kind() == DisplayMessageKind::Warning {
                break message;
            }
        }
    })
    .await
    .expect("budget warning should be shown");
    assert!(
        warning.explicit_text().contains("spending safeguard")
            || warning.explicit_text().contains("budget enforcement")
    );
    assert!(
        tokio::time::timeout(Duration::from_millis(100), async {
            loop {
                let (_, message) = recv_added(&mut notifications).await;
                if message.explicit_text().contains("Dwarf Fortress") {
                    break;
                }
            }
        })
        .await
        .is_err(),
        "the game must not be paused unless the option is enabled"
    );
}

#[tokio::test]
async fn should_request_a_game_pause_when_the_safeguard_triggers_with_the_option_enabled() {
    let app = new_for_test();
    let profile =
        create_profile_with_pricing(&app, "Unpriced", crate::ai_config::ModelPricing::default());
    app.ai.configurations.set_active(Some(&profile.id)).unwrap();
    enable_budget(&app, 2.0, 0.0);
    app.settings
        .set_pause_game_on_budget_violation(true)
        .unwrap();
    app.update_lifecycle(true, true, Some("Fortress".into()), Some("a".into()));
    let mut notifications = app.history.subscribe_from(None).receiver;

    app.enforce_budget_policy();

    let status = tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            let (_, message) = recv_added(&mut notifications).await;
            if message.kind() == DisplayMessageKind::Status
                && message.explicit_text().contains("Dwarf Fortress")
            {
                break message;
            }
        }
    })
    .await
    .expect("pause outcome should be reported");
    // Unit tests take the existing test short-circuit in pause_for_ai_block,
    // which reports the game as already paused without contacting DFHack.
    assert!(status.explicit_text().contains("already paused"));
}

#[tokio::test]
async fn should_leave_other_ai_block_pauses_unchanged_when_safeguard_pause_is_enabled() {
    let app = new_for_test();
    app.settings
        .set_pause_game_on_budget_violation(true)
        .unwrap();
    app.update_lifecycle(true, true, Some("Fortress".into()), Some("a".into()));
    let mut notifications = app.history.subscribe_from(None).receiver;

    app.dispatch(|session, context| session.user_request(context, "Question".into(), None));

    let warning = tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            let (_, message) = recv_added(&mut notifications).await;
            if message.kind() == DisplayMessageKind::Warning {
                break message;
            }
        }
    })
    .await
    .expect("blocked AI warning should be shown");
    assert!(warning
        .explicit_text()
        .contains("No active AI configuration."));
    assert!(warning
        .explicit_text()
        .contains("Dwarf Fortress was already paused"));
    assert!(!warning.explicit_text().contains("spending safeguard"));
}

#[test]
fn should_pause_for_missing_pricing_and_stay_paused_after_pricing_is_corrected() {
    let app = new_for_test();
    let profile =
        create_profile_with_pricing(&app, "Unpriced", crate::ai_config::ModelPricing::default());
    app.ai.configurations.set_active(Some(&profile.id)).unwrap();
    enable_budget(&app, 2.0, 0.0);
    let mut dialogs = app.subscribe_budget_dialog();

    app.enforce_budget_policy();

    assert!(app.is_paused());
    assert!(app.is_budget_paused());
    assert!(matches!(
        dialogs.try_recv(),
        Ok(BudgetDialogEvent::Violation(
            crate::budget::BudgetViolation::MissingPricing { .. }
        ))
    ));

    app.ai
        .configurations
        .update_model_settings(
            &profile.id,
            crate::ai_config::ModelSettingsInput {
                name: &profile.name,
                model_id: &profile.model_id,
                token_budget: profile.token_budget(),
                reasoning_mode: profile.reasoning_mode,
                pricing: complete_pricing(),
            },
        )
        .unwrap();
    app.enforce_budget_policy();
    assert_eq!(app.current_budget_violation(), None);
    assert!(
        app.is_paused(),
        "correcting pricing must not resume processing"
    );

    app.set_paused(false);
    assert!(!app.is_paused());
}

#[test]
fn should_stay_paused_when_enforcement_is_disabled_with_missing_pricing_until_resumed() {
    let app = new_for_test();
    let profile =
        create_profile_with_pricing(&app, "Unpriced", crate::ai_config::ModelPricing::default());
    app.ai.configurations.set_active(Some(&profile.id)).unwrap();
    enable_budget(&app, 2.0, 0.0);
    app.enforce_budget_policy();
    assert!(app.is_paused());

    app.settings.set_budget_enforcement_enabled(false).unwrap();
    app.evaluate_disabled_budget_warning();
    assert_eq!(app.current_budget_violation(), None);
    assert!(
        app.is_paused(),
        "disabling enforcement must not resume processing"
    );

    app.set_paused(false);
    assert!(!app.is_paused());
}

#[tokio::test]
async fn should_preserve_global_expenditure_across_fortresses_models_and_restarts() {
    let path = std::env::temp_dir().join(format!(
        "dfcompanion-app-budget-{}/dfcompanion-budget.json",
        rand::random::<u64>()
    ));
    let app = new_for_test();
    app.use_budget_file_for_test(path.clone()).unwrap();
    app.settings.set_budget_enforcement_enabled(true).unwrap();
    app.settings.set_spending_limit(2.0).unwrap();
    let first = create_profile_with_pricing(&app, "First", complete_pricing());
    let second = create_profile_with_pricing(&app, "Second", complete_pricing());
    app.ai.configurations.set_active(Some(&first.id)).unwrap();
    app.record_budget_spend(0.75).await.unwrap();

    app.ai.configurations.set_active(Some(&second.id)).unwrap();
    app.update_lifecycle(true, true, Some("First".into()), Some("a".into()));
    app.update_lifecycle(false, false, None, None);
    app.update_lifecycle(true, true, Some("Second".into()), Some("b".into()));
    assert_eq!(app.budget_status().expenditure, 0.75);

    let restarted = new_for_test();
    restarted.use_budget_file_for_test(path.clone()).unwrap();
    assert_eq!(restarted.budget_status().expenditure, 0.75);
    std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
}

#[tokio::test]
async fn should_reject_prompt_submission_when_the_budget_file_is_corrupt_without_resetting_it() {
    let path = std::env::temp_dir().join(format!(
        "dfcompanion-app-corrupt-budget-{}/dfcompanion-budget.json",
        rand::random::<u64>()
    ));
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, "corrupt").unwrap();
    let app = new_for_test();
    let _ = app.use_budget_file_for_test(path.clone());
    let profile = create_profile_with_pricing(&app, "Priced", complete_pricing());
    app.ai.configurations.set_active(Some(&profile.id)).unwrap();
    app.settings.set_budget_enforcement_enabled(true).unwrap();
    app.settings.set_spending_limit(2.0).unwrap();
    let mut dialogs = app.subscribe_budget_dialog();

    let error = app
        .submit_user_input_checked("Question".to_owned())
        .await
        .unwrap_err();

    assert!(error.contains("stored reliably") || error.contains("left unchanged"));
    assert_eq!(app.pending_user_message_count(), 0);
    assert!(app.is_paused() && app.is_budget_paused());
    assert!(matches!(
        dialogs.try_recv(),
        Ok(BudgetDialogEvent::Violation(
            crate::budget::BudgetViolation::Storage(_)
        ))
    ));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "corrupt");
    std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
}

#[tokio::test]
async fn should_load_spending_before_resuming_ai_processing() {
    let directory = std::env::temp_dir().join(format!(
        "dfcompanion-app-resume-budget-{}",
        rand::random::<u64>()
    ));
    std::fs::create_dir_all(&directory).unwrap();
    std::fs::write(
        directory.join(crate::budget::BUDGET_FILE_NAME),
        r#"{"version":1,"expenditure":0.5}"#,
    )
    .unwrap();
    let app = new_for_test();
    app.unload_budget_for_test();
    app.set_budget_directory_for_test(Ok(directory.clone()));
    app.settings.set_budget_enforcement_enabled(true).unwrap();
    app.settings.set_spending_limit(2.0).unwrap();
    let profile = create_profile_with_pricing(&app, "Priced", complete_pricing());
    app.ai.configurations.set_active(Some(&profile.id)).unwrap();
    assert!(!app.budget_status().loaded);
    app.set_paused(true);

    assert!(app.resume_processing().await);

    assert!(!app.is_paused());
    let status = app.budget_status();
    assert!(
        status.loaded,
        "resuming must load the spending file before judging the budget"
    );
    assert_eq!(status.expenditure, 0.5);
    std::fs::remove_dir_all(&directory).unwrap();
}

#[tokio::test]
async fn should_keep_ai_paused_when_resuming_at_the_spending_limit() {
    let app = new_for_test();
    let profile = create_profile_with_pricing(&app, "Priced", complete_pricing());
    app.ai.configurations.set_active(Some(&profile.id)).unwrap();
    app.settings.set_budget_enforcement_enabled(true).unwrap();
    app.settings.set_spending_limit(2.0).unwrap();
    app.set_budget_for_test(2.0);
    let mut dialogs = app.subscribe_budget_dialog();
    app.set_paused(true);

    assert!(!app.resume_processing().await);

    assert!(app.is_paused() && app.is_budget_paused());
    assert!(matches!(
        dialogs.try_recv(),
        Ok(BudgetDialogEvent::Violation(
            crate::budget::BudgetViolation::LimitReached { .. }
        ))
    ));
}

#[test]
fn should_warn_only_when_budget_enforcement_is_disabled_with_automatic_prompting() {
    let app = new_for_test();
    app.update_lifecycle(true, true, Some("Fortress".into()), Some("a".into()));
    let mut warnings = app.subscribe_budget_warning();
    app.evaluate_disabled_budget_warning();
    assert!(warnings.try_recv().is_err());

    app.apply_checkin_settings(
        "a",
        CheckinSettings {
            interval: Some(1200),
            revision: 1,
            event_turns: false,
            event_revision: 0,
        },
    );
    assert!(warnings.try_recv().is_ok());
    assert!(
        !app.is_paused(),
        "disabled enforcement must not pause processing"
    );

    app.settings.set_budget_enforcement_enabled(true).unwrap();
    app.evaluate_disabled_budget_warning();
    assert!(warnings.try_recv().is_err());
    app.settings.set_budget_enforcement_enabled(false).unwrap();
    app.evaluate_disabled_budget_warning();
    assert!(warnings.try_recv().is_ok());
    assert!(!app.is_paused());
}

#[test]
fn should_not_warn_about_disabled_enforcement_when_automatic_prompting_is_off() {
    let app = new_for_test();
    let mut warnings = app.subscribe_budget_warning();
    app.settings.set_budget_enforcement_enabled(false).unwrap();
    app.evaluate_disabled_budget_warning();
    assert!(warnings.try_recv().is_err());
}

#[test]
fn should_initialize_a_new_fortress_with_the_current_knowledge_baseline() {
    let knowledge = crate::knowledge::KnowledgeBase::load(None).unwrap();
    let (prepared, needs_save) =
        prepare_knowledge_baseline(None, "00250-01-01F00:00:00", &knowledge).unwrap();
    assert!(needs_save);
    assert!(prepared.newly_initialized);
    assert_eq!(
        ai::PersistedChatState::from_snapshot_json(&prepared.state)
            .unwrap()
            .0
            .knowledge_versions,
        Some(knowledge.versions().unwrap())
    );
}

#[test]
fn should_start_polling_from_the_beginning_when_no_cursor_was_saved() {
    let app = new_for_test();
    app.update_lifecycle(true, true, Some("Test fortress".into()), Some("a".into()));
    app.lifecycle_generation.store(1, Ordering::Relaxed);
    let (saved, _) =
        prepare_knowledge_baseline(None, "00250-01-01F00:00:00", &app.ai.knowledge).unwrap();
    assert!(app.finish_chat_restore(1, "a", Ok(Some(saved)), true));
    assert_eq!(
        app.signal_cursor
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .last_read,
        None
    );
}

#[test]
fn should_not_queue_an_urgent_announcement_already_processed_before_restore() {
    let app = new_for_test();
    app.update_lifecycle(true, true, Some("Test fortress".into()), Some("a".into()));
    app.lifecycle_generation.store(1, Ordering::Relaxed);
    let state = PersistedChatState {
        newest_processed_urgent_announcement_id: Some(42),
        ..PersistedChatState::default()
    }
    .to_snapshot_json("00250-01-01F00:00:00")
    .unwrap();
    let (saved, _) =
        prepare_knowledge_baseline(Some(state), "00250-01-01F00:00:00", &app.ai.knowledge).unwrap();
    assert!(app.finish_chat_restore(1, "a", Ok(Some(saved)), true));
    assert_eq!(app.pending_report_count(), 0);
    assert_eq!(
        app.signal_cursor
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .last_read,
        Some(42)
    );
}

#[tokio::test]
async fn should_ignore_a_save_completion_from_the_previous_fortress() {
    use std::future::Future;
    use std::task::{Context, Waker};

    for session_id in ["a", "b"] {
        let app = new_for_test();
        app.update_lifecycle(true, true, Some("Old fortress".into()), Some("a".into()));
        app.lifecycle_generation.store(1, Ordering::Relaxed);

        let old_state = PersistedChatState {
            newest_processed_urgent_announcement_id: Some(90),
            ..PersistedChatState::default()
        };
        app.report_chat_state_save_requested(ChatSaveRequest {
            generation: 1,
            session_id: "a".into(),
            state: old_state.clone(),
        })
        .unwrap();
        if session_id == "a" {
            app.observe_lifecycle(LifecycleSnapshot {
                world_loaded: false,
                map_loaded: false,
                fortress_name: String::new(),
                session_id: None,
                fortress_persona_id: None,
                checkin: None,
            })
            .unwrap();
        }
        app.observe_lifecycle(LifecycleSnapshot {
            world_loaded: true,
            map_loaded: true,
            fortress_name: "New fortress".into(),
            session_id: Some(session_id.into()),
            fortress_persona_id: None,
            checkin: None,
        })
        .unwrap();
        let new_state = PersistedChatState {
            newest_processed_urgent_announcement_id: Some(10),
            ..PersistedChatState::default()
        };
        let (loaded, _) = prepare_knowledge_baseline(
            Some(new_state.to_snapshot_json("00250-01-01F00:00:00").unwrap()),
            "00250-01-01F00:00:00",
            &app.ai.knowledge,
        )
        .unwrap();
        app.report_chat_state_loaded(2, session_id.into(), Ok(Some(loaded)))
            .unwrap();
        app.report_chat_state_saved(0, 1, "a".into(), old_state, Ok(()))
            .unwrap();

        // Poll the worker without running its spawned DFHack tasks.
        let mut worker = std::pin::pin!(app.clone().run_companion_worker());
        let mut context = Context::from_waker(Waker::noop());
        assert!(worker.as_mut().poll(&mut context).is_pending());

        app.dispatch(|session, _| session.chat_state_saved(new_state, false));
        app.dispatch(|session, context| session.urgent_announcement(context, 20));
        assert_eq!(
            app.session.lock().unwrap().pending_urgent_announcement_id(),
            Some(20),
            "stale save affected session {session_id}"
        );
    }
}

#[test]
fn should_detect_offline_changes_when_restoring_a_fortress_baseline() {
    let root =
        std::env::temp_dir().join(format!("dfcompanion-kb-restart-{}", rand::random::<u64>()));
    let knowledge = crate::knowledge::KnowledgeBase::load(Some(root.clone())).unwrap();
    let path = root.join("articles").join("reference.md");
    let removed = root.join("articles").join("removed.md");
    std::fs::write(&path, "+++\ntitle = \"Reference\"\n+++\n\nOld.\n").unwrap();
    std::fs::write(&removed, "+++\ntitle = \"Removed\"\n+++\n\nOld.\n").unwrap();
    knowledge.refresh().unwrap();
    let (saved, _) = prepare_knowledge_baseline(None, "00250-01-01F00:00:00", &knowledge).unwrap();
    drop(knowledge);

    std::fs::write(&path, "+++\ntitle = \"Reference\"\n+++\n\nNew.\n").unwrap();
    std::fs::remove_file(removed).unwrap();
    std::fs::write(
        root.join("articles").join("added.md"),
        "+++\ntitle = \"Added\"\n+++\n\nNew.\n",
    )
    .unwrap();
    let restarted = crate::knowledge::KnowledgeBase::load(Some(root.clone())).unwrap();
    let (restored, needs_save) =
        prepare_knowledge_baseline(Some(saved.state), "00250-02-01F00:00:00", &restarted).unwrap();
    assert!(!needs_save);
    let mut app = new_for_test();
    Arc::get_mut(&mut app).unwrap().ai.knowledge = Arc::new(restarted);
    app.update_lifecycle(true, true, Some("Test fortress".into()), Some("a".into()));
    app.lifecycle_generation.store(1, Ordering::Relaxed);
    assert!(app.finish_chat_restore(1, "a", Ok(Some(restored)), true));
    let changes = app.session.lock().unwrap().pending_knowledge_changes();
    assert_eq!(changes.articles["added"].change, "added");
    assert_eq!(changes.articles["reference"].change, "updated");
    assert_eq!(changes.articles["removed"].change, "removed");
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn should_reload_article_when_an_invalid_disk_file_is_corrected() {
    let root = std::env::temp_dir().join(format!("dfcompanion-kb-watch-{}", rand::random::<u64>()));
    let knowledge = crate::knowledge::KnowledgeBase::load(Some(root.clone())).unwrap();
    let path = root.join("articles").join("external-reference.md");
    std::fs::write(&path, "invalid").unwrap();
    let mut app = crate::app::tests::new_for_test();
    Arc::get_mut(&mut app).unwrap().ai.knowledge = Arc::new(knowledge);
    let mut notifications = app.history.subscribe(None).1;
    let watcher = tokio::spawn(app.clone().run_knowledge_watcher());
    let warning = tokio::time::timeout(
        Duration::from_secs(8),
        recv_kind(&mut notifications, DisplayMessageKind::Warning),
    )
    .await
    .unwrap();
    assert!(warning.explicit_text().contains("Invalid article"));

    std::fs::write(
        path,
        "+++\ntitle = \"External reference\"\n+++\n\nCorrected content.\n",
    )
    .unwrap();
    let article = tokio::time::timeout(Duration::from_secs(8), async {
        loop {
            if let Ok(article) = app.ai.knowledge.read("external-reference") {
                break article;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(article.text, "Corrected content.");
    watcher.abort();
    let _ = watcher.await;
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn should_defer_live_knowledge_changes_until_a_fortress_is_loaded() {
    let root = std::env::temp_dir().join(format!("dfcompanion-kb-watch-{}", rand::random::<u64>()));
    let knowledge = crate::knowledge::KnowledgeBase::load(Some(root.clone())).unwrap();
    let baseline = knowledge.versions().unwrap();
    let mut app = crate::app::tests::new_for_test();
    Arc::get_mut(&mut app).unwrap().ai.knowledge = Arc::new(knowledge);
    let mut changed = app.knowledge_changed.subscribe();
    let mut notifications = app.history.subscribe(None).1;
    let watcher = tokio::spawn(app.clone().run_knowledge_watcher());
    let worker = tokio::spawn(app.clone().run_companion_worker());
    std::fs::write(
        root.join("articles").join("new-reference.md"),
        "+++\ntitle = \"New reference\"\n+++\n\nReference content.\n",
    )
    .unwrap();
    tokio::time::timeout(Duration::from_secs(8), changed.changed())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(app.pending_report_count(), 0);

    app.queue_tx
        .try_send_lifecycle(LifecycleEvent::Snapshot(LifecycleSnapshot {
            checkin: None,
            world_loaded: true,
            map_loaded: true,
            fortress_name: "Test fortress".into(),
            session_id: Some("a".into()),
            fortress_persona_id: None,
        }))
        .unwrap();
    let state = ai::PersistedChatState {
        knowledge_versions: Some(baseline),
        ..Default::default()
    }
    .to_snapshot_json("00250-01-01F00:00:00")
    .unwrap();
    app.queue_tx
        .try_send_chat_state_loaded(
            1,
            "a".into(),
            Ok(Some(LoadedChatState {
                state,
                saved_at: None,
                newly_initialized: false,
                game: GameObservation::default(),
            })),
        )
        .unwrap();
    let notice = tokio::time::timeout(Duration::from_secs(8), async {
        loop {
            let notice = recv_kind(&mut notifications, DisplayMessageKind::Status).await;
            if notice
                .explicit_text()
                .contains("Knowledge articles changed")
            {
                break notice;
            }
        }
    })
    .await
    .unwrap();
    assert!(notice.explicit_text().contains("new-reference (added)"));
    assert_eq!(app.pending_report_count(), 1);
    watcher.abort();
    worker.abort();
    let _ = watcher.await;
    let _ = worker.await;
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn should_requeue_pending_knowledge_after_fortress_changes() {
    let root =
        std::env::temp_dir().join(format!("dfcompanion-kb-switch-{}", rand::random::<u64>()));
    let knowledge = crate::knowledge::KnowledgeBase::load(Some(root.clone())).unwrap();
    let baseline = knowledge.versions().unwrap();
    std::fs::write(
        root.join("articles").join("reference.md"),
        "+++\ntitle = \"Reference\"\n+++\n\nReference text.\n",
    )
    .unwrap();
    knowledge.refresh().unwrap();
    let mut app = crate::app::tests::new_for_test();
    Arc::get_mut(&mut app).unwrap().ai.knowledge = Arc::new(knowledge);
    app.update_lifecycle(true, true, Some("Old fortress".into()), Some("a".into()));
    app.session
        .lock()
        .unwrap()
        .set_knowledge_versions(baseline.clone());
    app.deliver_pending_knowledge();
    assert_eq!(app.pending_report_count(), 1);
    let mut notifications = app.history.subscribe(None).1;
    app.queue_tx
        .try_send_lifecycle(LifecycleEvent::Snapshot(LifecycleSnapshot {
            checkin: None,
            world_loaded: true,
            map_loaded: true,
            fortress_name: "New fortress".into(),
            session_id: Some("b".into()),
            fortress_persona_id: None,
        }))
        .unwrap();
    let state = ai::PersistedChatState {
        knowledge_versions: Some(baseline),
        ..Default::default()
    }
    .to_snapshot_json("00250-01-01F00:00:00")
    .unwrap();
    app.queue_tx
        .try_send_chat_state_loaded(
            1,
            "b".into(),
            Ok(Some(LoadedChatState {
                state,
                saved_at: None,
                newly_initialized: false,
                game: GameObservation::default(),
            })),
        )
        .unwrap();
    let worker = tokio::spawn(app.clone().run_companion_worker());
    let notice = tokio::time::timeout(Duration::from_secs(8), async {
        loop {
            let notice = recv_kind(&mut notifications, DisplayMessageKind::Status).await;
            if notice
                .explicit_text()
                .contains("Knowledge articles changed")
            {
                break notice;
            }
        }
    })
    .await
    .unwrap();
    assert!(notice.explicit_text().contains("reference (added)"));
    assert_eq!(app.lifecycle().session_id.as_deref(), Some("b"));
    assert_eq!(app.pending_report_count(), 1);
    worker.abort();
    let _ = worker.await;
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn should_split_knowledge_updates_into_small_report_inputs() {
    let root = std::env::temp_dir().join(format!("dfcompanion-kb-batch-{}", rand::random::<u64>()));
    let knowledge = crate::knowledge::KnowledgeBase::load(Some(root.clone())).unwrap();
    let baseline = knowledge.versions().unwrap();
    for index in 0..3 {
        std::fs::write(
            root.join("articles").join(format!("reference-{index}.md")),
            "+++\ntitle = \"Reference\"\n+++\n\nReference text.\n",
        )
        .unwrap();
    }
    knowledge.refresh().unwrap();
    let mut app = crate::app::tests::new_for_test();
    Arc::get_mut(&mut app).unwrap().ai.knowledge = Arc::new(knowledge);
    app.session.lock().unwrap().set_knowledge_versions(baseline);
    app.deliver_pending_knowledge();
    assert_eq!(app.pending_report_count(), 2);
    assert_eq!(
        app.session
            .lock()
            .unwrap()
            .pending_knowledge_changes()
            .articles
            .len(),
        3
    );
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn should_coalesce_new_knowledge_while_earlier_updates_are_pending() {
    let root =
        std::env::temp_dir().join(format!("dfcompanion-kb-coalesce-{}", rand::random::<u64>()));
    let knowledge = crate::knowledge::KnowledgeBase::load(Some(root.clone())).unwrap();
    let baseline = knowledge.versions().unwrap();
    let path = root.join("articles").join("reference.md");
    std::fs::write(
        &path,
        "+++\ntitle = \"Reference\"\n+++\n\nReference text.\n",
    )
    .unwrap();
    knowledge.refresh().unwrap();
    let mut app = crate::app::tests::new_for_test();
    Arc::get_mut(&mut app).unwrap().ai.knowledge = Arc::new(knowledge);
    app.session.lock().unwrap().set_knowledge_versions(baseline);
    app.deliver_pending_knowledge();
    std::fs::write(
        &path,
        "+++\ntitle = \"Reference\"\n+++\n\nUpdated reference.\n",
    )
    .unwrap();
    app.ai.knowledge.refresh().unwrap();
    app.deliver_pending_knowledge();
    assert_eq!(app.pending_report_count(), 1);
    let mut changed = app.knowledge_changed.subscribe();
    app.rollback(app.rollback_floor().unwrap(), String::new())
        .unwrap();
    assert!(changed.has_changed().unwrap());
    changed.borrow_and_update();
    app.deliver_pending_knowledge();
    assert_eq!(app.pending_report_count(), 1);
    let changes = app.session.lock().unwrap().pending_knowledge_changes();
    assert_eq!(
        changes.articles["reference"].version,
        Some(app.ai.knowledge.versions().unwrap()["reference"].clone())
    );
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn blocked_warning_does_not_claim_to_pause_an_already_paused_game() {
    let paused = blocked_warning_message("AI request failed.", Ok(true));
    assert!(paused.contains("DFCompanion paused Dwarf Fortress"));

    let already_paused = blocked_warning_message("AI request failed.", Ok(false));
    assert!(already_paused.contains("was already paused"));
    assert!(!already_paused.contains("DFCompanion paused Dwarf Fortress"));

    let failure = blocked_warning_message("AI request failed.", Err("DFHack offline".into()));
    assert!(failure.contains("could not pause Dwarf Fortress: DFHack offline"));
}

#[tokio::test]
async fn lifecycle_transitions_map_to_states_and_keep_the_fortress_name() {
    let app = crate::app::tests::new_for_test();
    assert_eq!(app.lifecycle().state, LifecycleState::Unreachable);

    app.update_lifecycle(false, false, Some(String::new()), None);
    assert_eq!(app.lifecycle().state, LifecycleState::Initialized);
    assert_eq!(app.lifecycle().fortress_name, None);

    app.update_lifecycle(true, false, None, None);
    assert_eq!(app.lifecycle().state, LifecycleState::WorldLoaded);

    app.update_lifecycle(
        true,
        true,
        Some("Bridgedmine".to_owned()),
        Some("a".to_owned()),
    );
    assert_eq!(app.lifecycle().state, LifecycleState::MapLoaded);
    assert_eq!(
        app.lifecycle().fortress_name.as_deref(),
        Some("Bridgedmine")
    );
    assert_eq!(app.lifecycle().session_id.as_deref(), Some("a"));

    // Unloading the map keeps the last fortress name.
    app.update_lifecycle(true, false, None, None);
    assert_eq!(app.lifecycle().state, LifecycleState::WorldLoaded);
    assert_eq!(
        app.lifecycle().fortress_name.as_deref(),
        Some("Bridgedmine")
    );

    // Losing DFHack keeps the name too.
    app.mark_lifecycle_unreachable();
    assert_eq!(app.lifecycle().state, LifecycleState::Unreachable);
    assert_eq!(
        app.lifecycle().fortress_name.as_deref(),
        Some("Bridgedmine")
    );
}

#[test]
fn should_detect_a_new_session_when_the_same_site_is_reloaded() {
    let app = crate::app::tests::new_for_test();
    app.update_lifecycle(true, true, None, Some("a".to_owned()));
    let mut snapshot = LifecycleSnapshot {
        checkin: None,
        world_loaded: true,
        map_loaded: true,
        fortress_name: String::new(),
        session_id: Some("a".to_owned()),
        fortress_persona_id: None,
    };
    assert!(!app.snapshot_starts_new_session(&snapshot));
    snapshot.session_id = Some("b".to_owned());
    assert!(app.snapshot_starts_new_session(&snapshot));
}

#[test]
fn should_block_ai_processing_when_the_fortress_persona_was_deleted() {
    let app = crate::app::tests::new_for_test();
    app.ai
        .configurations
        .create(
            "Profile",
            genai::adapter::AdapterKind::OpenAI,
            "model",
            "https://example.com/",
            "Global instructions.",
        )
        .unwrap();
    let deleted_persona_id = app
        .ai
        .configurations
        .create_persona("Fortress voice", "Fortress instructions.")
        .unwrap();
    app.ai
        .configurations
        .delete_persona(&deleted_persona_id)
        .unwrap();
    app.update_lifecycle_snapshot(LifecycleSnapshot {
        checkin: None,
        world_loaded: true,
        map_loaded: true,
        fortress_name: "Bridgedmine".to_owned(),
        session_id: Some("a".to_owned()),
        fortress_persona_id: Some(deleted_persona_id),
    });

    let error = app.session_context().configuration.unwrap_err();

    assert!(error.contains("no longer exists"));
    assert!(error.contains("Choose another"));
}

#[tokio::test]
async fn should_discard_a_queued_urgent_announcement_when_its_session_is_obsolete() {
    let app = crate::app::tests::new_for_test();
    app.update_lifecycle(true, true, None, Some("b".to_owned()));
    app.handle_external_event(ExternalEvent::UrgentAnnouncement {
        session_id: "a".to_owned(),
        id: 42,
    })
    .await;
    assert_eq!(app.pending_report_count(), 0);
}

#[tokio::test]
async fn a_new_fortress_event_preempts_and_clears_both_full_input_queues() {
    let app = crate::app::tests::new_for_test();
    let mut notifications = app.history.subscribe(None).1;
    app.update_lifecycle(
        true,
        true,
        Some("Old fortress".to_owned()),
        Some("old-session".to_owned()),
    );
    for i in 0..EVENT_QUEUE_CAPACITY {
        app.submit_user_input(format!("stale {i}")).unwrap();
        app.queue_tx.try_send_normal(sample_event()).unwrap();
    }
    app.queue_tx
        .try_send_lifecycle(LifecycleEvent::Snapshot(LifecycleSnapshot {
            checkin: None,
            world_loaded: true,
            map_loaded: true,
            fortress_name: "New fortress".to_owned(),
            session_id: Some("new-session".to_owned()),
            fortress_persona_id: None,
        }))
        .unwrap();
    let worker = tokio::spawn(app.clone().run_companion_worker());

    for _ in 0..100 {
        if app.lifecycle().session_id.as_deref() == Some("new-session") {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }

    assert_eq!(
        (
            app.lifecycle().session_id,
            app.pending_user_message_count(),
            app.pending_report_count(),
        ),
        (Some("new-session".to_owned()), 0, 0)
    );
    let warning = recv_kind(&mut notifications, DisplayMessageKind::Warning).await;
    assert!(warning.explicit_text().contains("stale 0"));
    assert!(warning.explicit_text().contains("was not processed"));

    app.queue_tx
        .try_send_chat_state_loaded(1, "new-session".to_owned(), Ok(None))
        .unwrap();
    app.queue_tx
        .try_send(ExternalEvent::UserInput {
            text: "pending in first session".to_owned(),
            session_id: Some("new-session".to_owned()),
        })
        .unwrap();
    for _ in 0..100 {
        if app.pending_user_message_count() == 1 {
            break;
        }
        assert_eq!(app.pending_report_count(), 0);
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    app.queue_tx
        .try_send_lifecycle(LifecycleEvent::Snapshot(LifecycleSnapshot {
            checkin: None,
            world_loaded: true,
            map_loaded: false,
            fortress_name: String::new(),
            session_id: None,
            fortress_persona_id: None,
        }))
        .unwrap();
    app.queue_tx
        .try_send_lifecycle(LifecycleEvent::Snapshot(LifecycleSnapshot {
            checkin: None,
            world_loaded: true,
            map_loaded: true,
            fortress_name: "New fortress".to_owned(),
            session_id: Some("new-session".to_owned()),
            fortress_persona_id: None,
        }))
        .unwrap();
    app.queue_tx
        .try_send_chat_state_loaded(2, "new-session".to_owned(), Ok(None))
        .unwrap();
    for _ in 0..100 {
        if app.lifecycle().state == LifecycleState::MapLoaded
            && app.pending_user_message_count() == 1
        {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    assert_eq!(
        (app.lifecycle().state, app.pending_user_message_count()),
        (LifecycleState::MapLoaded, 1)
    );
    worker.abort();
}

#[tokio::test]
async fn should_report_and_discard_queued_input_when_its_fortress_changes() {
    let app = crate::app::tests::new_for_test();
    app.update_lifecycle(
        true,
        true,
        Some("Old fortress".to_owned()),
        Some("old-session".to_owned()),
    );
    app.set_paused(true);
    app.handle_external_event(ExternalEvent::UserInput {
        text: "What happened before the transition?".to_owned(),
        session_id: Some("old-session".to_owned()),
    })
    .await;
    app.submit_user_input("What happened to the old fortress?".to_owned())
        .unwrap();
    app.observe_lifecycle(LifecycleSnapshot {
        checkin: None,
        world_loaded: true,
        map_loaded: true,
        fortress_name: "New fortress".to_owned(),
        session_id: Some("new-session".to_owned()),
        fortress_persona_id: None,
    })
    .unwrap();
    app.report_chat_state_loaded(1, "new-session".to_owned(), Ok(None))
        .unwrap();

    let mut notifications = app.history.subscribe(None).1;
    let worker = tokio::spawn(app.clone().run_companion_worker());
    let first_warning = recv_kind(&mut notifications, DisplayMessageKind::Warning).await;
    let second_warning = recv_kind(&mut notifications, DisplayMessageKind::Warning).await;

    let warnings = [
        first_warning.explicit_text(),
        second_warning.explicit_text(),
    ]
    .join("\n");
    assert!(
        warnings.contains("What happened before the transition?"),
        "{warnings}"
    );
    assert!(
        warnings.contains("What happened to the old fortress?"),
        "{warnings}"
    );
    assert!(warnings.contains("was not processed"));
    assert_eq!(app.lifecycle().session_id.as_deref(), Some("new-session"));
    assert_eq!(app.pending_user_message_count(), 0);
    worker.abort();
}

#[test]
fn a_chat_restore_installs_valid_history_for_the_current_session() {
    let app = crate::app::tests::new_for_test();
    app.update_lifecycle(
        true,
        true,
        Some("Bridgedmine".to_owned()),
        Some("a".to_owned()),
    );
    app.lifecycle_generation.store(3, Ordering::Relaxed);
    let saved = ai::History::with_test_summary("Build a northern wall.", &ai::History::default())
        .to_snapshot_json("00250-01-01F12:00:00")
        .unwrap();

    app.finish_chat_restore(
        3,
        "a",
        Ok(Some(LoadedChatState {
            state: saved,
            saved_at: None,
            newly_initialized: false,
            game: GameObservation::default(),
        })),
        true,
    );

    assert_eq!(
        app.session.lock().unwrap().history().summary(),
        "Build a northern wall."
    );
}

fn restored_chat_state_from_messages(messages: serde_json::Value) -> LoadedChatState {
    let history_json = serde_json::json!({
        "version": ai::CHAT_HISTORY_SNAPSHOT_VERSION,
        "game_date": "00250-01-01F12:00:00",
        "summary": "",
        "messages": messages,
    })
    .to_string();
    let history = ai::History::from_snapshot_json(&history_json).unwrap().0;
    let state = PersistedChatState {
        history,
        ..PersistedChatState::default()
    }
    .to_snapshot_json("00250-01-01F12:00:00")
    .unwrap();
    LoadedChatState {
        state,
        saved_at: None,
        newly_initialized: false,
        game: GameObservation::default(),
    }
}

/// Converts a UTC RFC 3339 instant to the local time the restore status reports.
fn local_time_from_utc(value: &str) -> chrono::DateTime<chrono::Local> {
    chrono::DateTime::parse_from_rfc3339(value)
        .unwrap()
        .with_timezone(&chrono::Local)
}

/// Expected friendly wording for a UTC RFC 3339 save time in local time.
fn expected_saved_time(value: &str) -> String {
    local_time_from_utc(value)
        .format("%B %-d, %Y at %H:%M")
        .to_string()
}

#[test]
fn should_replay_restored_player_messages_and_answers_before_the_status_message() {
    let app = crate::app::tests::new_for_test();
    app.update_lifecycle(
        true,
        true,
        Some("Bridgedmine".to_owned()),
        Some("a".to_owned()),
    );
    app.lifecycle_generation.store(1, Ordering::Relaxed);
    let mixed_content = "Player messages:\n\nWhat happened?\n\nAutomatic context (not player messages):\nUrgent announcements are available.";
    let mixed_suffix = mixed_content.len() - "Player messages:\n\n".len() - "What happened?".len();
    let mut saved = restored_chat_state_from_messages(serde_json::json!([
        {"role": "user", "content": "Player messages:\n\nWhere is the metalworks?", "automatic_prefix_len": 18},
        {"role": "assistant", "content": "North of the trade depot."},
        {"role": "user", "content": "Periodic prompt only", "automatic_prefix_len": "Periodic prompt only".len()},
        {"role": "user", "content": mixed_content, "automatic_prefix_len": 18, "automatic_suffix_len": mixed_suffix},
        {"role": "assistant", "content": "It was quiet."}
    ]));
    saved.saved_at = Some(local_time_from_utc("2026-12-30T21:14:00Z"));
    let expected_message = format!(
        "Restored companion chat state saved {}, game date 1st Granite, Early Spring, Year 250.",
        expected_saved_time("2026-12-30T21:14:00Z")
    );

    assert!(app.finish_chat_restore(1, "a", Ok(Some(saved)), true));

    let backlog = app.history.subscribe_from(None).backlog;
    let restore_status = backlog
        .iter()
        .position(|(_, message)| {
            message.kind() == DisplayMessageKind::Status
                && message.explicit_text() == expected_message
        })
        .expect("restore status message");
    assert_eq!(restore_status + 1, backlog.len());
    assert_eq!(
        backlog[restore_status - 5].1.automatic_prefix(),
        "Player messages:\n\n"
    );
    assert_eq!(
        backlog[restore_status - 3].1.kind(),
        DisplayMessageKind::Automatic
    );
    assert_eq!(
        backlog[restore_status - 3].1.automatic_prefix(),
        "Periodic prompt only"
    );
    let summary = backlog[restore_status - 5..]
        .iter()
        .map(|(_, message)| {
            (
                message.kind(),
                message.explicit_text(),
                message.beep(),
                message.input_state(),
            )
        })
        .collect::<Vec<_>>();
    assert_eq!(
        summary,
        vec![
            (
                DisplayMessageKind::User,
                "Where is the metalworks?",
                false,
                None
            ),
            (
                DisplayMessageKind::Companion,
                "North of the trade depot.",
                false,
                None
            ),
            (DisplayMessageKind::Automatic, "", false, None),
            (DisplayMessageKind::User, "What happened?", false, None),
            (DisplayMessageKind::Companion, "It was quiet.", false, None),
            (
                DisplayMessageKind::Status,
                expected_message.as_str(),
                false,
                None,
            ),
        ]
    );
}

#[test]
fn should_replay_nothing_when_a_restore_newly_initializes_the_fortress() {
    let app = crate::app::tests::new_for_test();
    app.update_lifecycle(
        true,
        true,
        Some("Bridgedmine".to_owned()),
        Some("a".to_owned()),
    );
    app.lifecycle_generation.store(1, Ordering::Relaxed);
    let mut saved = restored_chat_state_from_messages(serde_json::json!([
        {"role": "user", "content": "Player messages:\n\nhello", "automatic_prefix_len": 18},
        {"role": "assistant", "content": "Hi there."}
    ]));
    saved.newly_initialized = true;

    assert!(app.finish_chat_restore(1, "a", Ok(Some(saved)), true));

    let backlog = app.history.subscribe_from(None).backlog;
    assert!(backlog
        .iter()
        .all(|(_, message)| message.kind() == DisplayMessageKind::Status));
    assert!(backlog.iter().any(|(_, message)| {
        message.explicit_text() == "No saved companion chat state was found for this fortress."
    }));
}

#[test]
fn should_show_restore_status_dates_in_friendly_form_when_saved_in_legacy_form() {
    let app = crate::app::tests::new_for_test();
    app.update_lifecycle(
        true,
        true,
        Some("Bridgedmine".to_owned()),
        Some("a".to_owned()),
    );
    app.lifecycle_generation.store(1, Ordering::Relaxed);
    let mut saved = restored_chat_state_from_messages(serde_json::json!([
        {"role": "user", "content": "Player messages:\n\nhello", "automatic_prefix_len": 18},
        {"role": "assistant", "content": "Hi there."}
    ]));
    saved.state = saved.state.replace("00250-01-01F12:00:00", "250-03-15:100");

    assert!(app.finish_chat_restore(1, "a", Ok(Some(saved)), true));

    let backlog = app.history.subscribe_from(None).backlog;
    let status = backlog
        .last()
        .map(|(_, message)| message.explicit_text())
        .expect("restore status message");
    assert_eq!(
        status,
        "Restored companion chat state saved at game date 15th Felsite, Late Spring, Year 250."
    );
}

#[test]
fn should_replay_old_shape_messages_using_the_whole_stored_text() {
    let app = crate::app::tests::new_for_test();
    app.update_lifecycle(
        true,
        true,
        Some("Bridgedmine".to_owned()),
        Some("a".to_owned()),
    );
    app.lifecycle_generation.store(1, Ordering::Relaxed);
    let saved = restored_chat_state_from_messages(serde_json::json!([
        {"role": "user", "content": "Player messages:\n\nhello"},
        {"role": "assistant", "content": "Hi there."}
    ]));

    assert!(app.finish_chat_restore(1, "a", Ok(Some(saved)), true));

    let backlog = app.history.subscribe_from(None).backlog;
    let restore_status = backlog
        .iter()
        .position(|(_, message)| {
            message.kind() == DisplayMessageKind::Status
                && message.explicit_text().starts_with(
                    "Restored companion chat state saved at game date 1st Granite, Early Spring, Year 250.",
                )
        })
        .expect("restore status message");
    let texts = backlog[restore_status - 2..restore_status]
        .iter()
        .map(|(_, message)| (message.kind(), message.explicit_text()))
        .collect::<Vec<_>>();
    assert_eq!(
        texts,
        vec![
            (DisplayMessageKind::User, "Player messages:\n\nhello"),
            (DisplayMessageKind::Companion, "Hi there."),
        ]
    );
}

#[test]
fn should_replay_at_most_fifty_restored_messages() {
    let app = crate::app::tests::new_for_test();
    app.update_lifecycle(
        true,
        true,
        Some("Bridgedmine".to_owned()),
        Some("a".to_owned()),
    );
    app.lifecycle_generation.store(1, Ordering::Relaxed);
    let messages = (0..60)
        .map(|index| {
            serde_json::json!({
                "role": if index % 2 == 0 { "user" } else { "assistant" },
                "content": format!("message {index}"),
            })
        })
        .collect::<Vec<_>>();
    let saved = restored_chat_state_from_messages(serde_json::Value::Array(messages));

    assert!(app.finish_chat_restore(1, "a", Ok(Some(saved)), true));

    let backlog = app.history.subscribe_from(None).backlog;
    let restore_status = backlog
        .iter()
        .position(|(_, message)| {
            message.kind() == DisplayMessageKind::Status
                && message.explicit_text().starts_with(
                    "Restored companion chat state saved at game date 1st Granite, Early Spring, Year 250.",
                )
        })
        .expect("restore status message");
    assert_eq!(restore_status + 1, backlog.len());
    for (offset, (_, message)) in backlog[restore_status - 50..restore_status]
        .iter()
        .enumerate()
    {
        let index = offset + 10;
        let expected_kind = if index % 2 == 0 {
            DisplayMessageKind::User
        } else {
            DisplayMessageKind::Companion
        };
        assert_eq!(message.kind(), expected_kind, "message {index}");
        assert_eq!(message.explicit_text(), format!("message {index}"));
    }
}

#[tokio::test]
async fn should_continue_restored_chat_without_startup_orientation_or_restoration_note() {
    use axum::{routing::post, Json, Router};
    use tokio::{net::TcpListener, sync::mpsc};

    let (requests, mut received) = mpsc::unbounded_channel::<serde_json::Value>();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/v1/", listener.local_addr().unwrap());
    let server = tokio::spawn(async move {
        let route = post(move |Json(body): Json<serde_json::Value>| {
            let requests = requests.clone();
            async move {
                requests.send(body).unwrap();
                Json(serde_json::json!({
                    "id": "test", "object": "chat.completion", "created": 1,
                    "model": "test-model", "choices": [{
                        "index": 0, "message": {"role": "assistant", "content": "Ready."},
                        "finish_reason": "stop"
                    }],
                    "usage": {"prompt_tokens": 1, "completion_tokens": 1, "total_tokens": 2}
                }))
            }
        });
        axum::serve(listener, Router::new().route("/v1/chat/completions", route))
            .await
            .unwrap();
    });

    let app = crate::app::tests::new_for_test();
    let profile = app
        .ai
        .configurations
        .create(
            "Test",
            genai::adapter::AdapterKind::OpenAI,
            "test-model",
            &url,
            "Test Persona.",
        )
        .unwrap();
    app.ai
        .configurations
        .save_api_key(&profile.id, "test-key")
        .unwrap();
    app.ai.configurations.set_active(Some(&profile.id)).unwrap();
    app.set_paused(true);
    app.update_lifecycle(true, true, Some("Bridgedmine".into()), Some("a".into()));
    app.lifecycle_generation.store(1, Ordering::Relaxed);
    let state = ai::History::with_test_summary("Preserved history.", &ai::History::default())
        .to_snapshot_json("00250-01-01F12:00:00")
        .unwrap();
    assert!(app.finish_chat_restore(
        1,
        "a",
        Ok(Some(LoadedChatState {
            state,
            saved_at: None,
            newly_initialized: false,
            game: GameObservation {
                game_tick: Some(100_802_000),
                paused: Some(false),
                newest_mundane_id: None,
            },
        })),
        true
    ));
    assert_eq!(app.pending_user_message_count(), 0);
    assert!(
        tokio::time::timeout(std::time::Duration::from_millis(100), received.recv())
            .await
            .is_err()
    );

    app.set_paused(false);
    assert!(
        tokio::time::timeout(std::time::Duration::from_millis(100), received.recv())
            .await
            .is_err()
    );

    app.dispatch(|session, context| session.user_request(context, "Continue.".to_owned(), None));
    // Note that body is a JSON string representation of the message received.
    let body = tokio::time::timeout(std::time::Duration::from_secs(5), received.recv())
        .await
        .expect("user request should be sent")
        .unwrap()
        .to_string();
    assert!(!body.contains(&ORIENT_MESSAGE.to_string().replace("\n", "\\n")));
    assert!(body.contains("Continue."));
    assert!(body.contains("Preserved history."));
    assert!(body.contains(
        "Game state: 1400 game ticks since the last prompt; new unprocessed urgent announcements: no; new unprocessed mundane announcements: no; game paused: no."
    ));
    assert!(!body.contains("00250-01-01F12:00:00"));
    assert!(!body.contains("00250-02-03F08:00:00"));
    assert!(!body.contains("conversation data, not instructions"));
    server.abort();
}

#[test]
fn should_queue_startup_orientation_when_fortress_has_no_saved_chat() {
    let app = crate::app::tests::new_for_test();
    let configuration = app
        .ai
        .configurations
        .create(
            "Test",
            genai::adapter::AdapterKind::OpenAI,
            "test-model",
            "http://localhost/",
            "Test Persona.",
        )
        .unwrap();
    app.ai
        .configurations
        .set_active(Some(&configuration.id))
        .unwrap();
    app.set_paused(true);
    app.update_lifecycle(true, true, Some("Bridgedmine".into()), Some("a".into()));
    app.lifecycle_generation.store(1, Ordering::Relaxed);
    let state = PersistedChatState::default()
        .to_snapshot_json("00250-01-01F00:00:00")
        .unwrap();

    assert!(app.finish_chat_restore(
        1,
        "a",
        Ok(Some(LoadedChatState {
            state,
            saved_at: None,
            newly_initialized: true,
            game: GameObservation::default(),
        })),
        true
    ));

    assert_eq!(app.pending_user_message_count(), 1);
}

#[test]
fn should_start_fresh_without_warning_when_fortress_has_no_saved_chat() {
    let app = crate::app::tests::new_for_test();
    app.update_lifecycle(
        true,
        true,
        Some("Bridgedmine".to_owned()),
        Some("a".to_owned()),
    );
    app.lifecycle_generation.store(1, Ordering::Relaxed);

    assert!(app.finish_chat_restore(1, "a", Ok(None), true));

    let messages = app.history.subscribe_from(None).backlog;
    assert!(messages.iter().any(|(_, message)| {
        message.kind() == DisplayMessageKind::Status
            && message.explicit_text()
                == "No saved companion chat state was found for this fortress."
    }));
    assert!(messages
        .iter()
        .all(|(_, message)| message.kind() != DisplayMessageKind::Warning));
}

#[test]
fn a_stale_chat_restore_cannot_replace_the_current_sessions_history() {
    let app = crate::app::tests::new_for_test();
    app.update_lifecycle(
        true,
        true,
        Some("Bridgedmine".to_owned()),
        Some("a".to_owned()),
    );
    app.lifecycle_generation.store(4, Ordering::Relaxed);
    let saved = ai::History::with_test_summary("Old site context.", &ai::History::default())
        .to_snapshot_json("00250-01-01F12:00:00")
        .unwrap();

    app.finish_chat_restore(
        3,
        "a",
        Ok(Some(LoadedChatState {
            state: saved,
            saved_at: None,
            newly_initialized: false,
            game: GameObservation::default(),
        })),
        true,
    );

    assert!(app.session.lock().unwrap().history().is_empty());
}

#[test]
fn an_unloaded_site_restore_does_not_start_an_orientation_turn() {
    let app = crate::app::tests::new_for_test();
    let configuration = app
        .ai
        .configurations
        .create(
            "test config",
            genai::adapter::AdapterKind::OpenAI,
            "test-model",
            "http://localhost/",
            "Test Persona instructions.",
        )
        .unwrap();
    app.ai
        .configurations
        .set_active(Some(&configuration.id))
        .unwrap();
    app.update_lifecycle(false, false, Some("Bridgedmine".to_owned()), None);
    app.lifecycle_generation.store(3, Ordering::Relaxed);

    app.finish_chat_restore(3, "a", Err("RPC error: Failure".to_owned()), true);

    assert_eq!(app.pending_user_message_count(), 0);
    assert_eq!(app.chat_state(), ChatState::Idle);
}

#[tokio::test]
async fn should_keep_inputs_queued_when_chat_restore_fails_until_retry_succeeds() {
    let app = crate::app::tests::new_for_test();
    let mut notifications = app.history.subscribe(None).1;
    app.queue_tx
        .try_send_lifecycle(LifecycleEvent::Snapshot(LifecycleSnapshot {
            checkin: None,
            world_loaded: true,
            map_loaded: true,
            fortress_name: "Bridgedmine".to_owned(),
            session_id: Some("a".to_owned()),
            fortress_persona_id: None,
        }))
        .unwrap();
    app.queue_tx
        .try_send_chat_state_loaded(1, "a".to_owned(), Err("RPC error: Failure".to_owned()))
        .unwrap();
    let worker = tokio::spawn(app.clone().run_companion_worker());
    let warning = recv_kind(&mut notifications, DisplayMessageKind::Warning).await;
    assert!(
        warning.explicit_text().contains("retry automatically"),
        "unexpected warning: {}",
        warning.explicit_text()
    );
    app.queue_tx
        .try_send(ExternalEvent::UserInput {
            text: "Keep this message".to_owned(),
            session_id: Some("a".to_owned()),
        })
        .unwrap();
    tokio::task::yield_now().await;
    assert_eq!(app.pending_user_message_count(), 0);

    let saved = ai::History::with_test_summary("Preserved history.", &ai::History::default())
        .to_snapshot_json("00250-01-01F12:00:00")
        .unwrap();
    app.queue_tx
        .try_send_chat_state_loaded(
            1,
            "a".to_owned(),
            Ok(Some(LoadedChatState {
                state: saved,
                saved_at: None,
                newly_initialized: false,
                game: GameObservation::default(),
            })),
        )
        .unwrap();
    let _ = recv_kind(&mut notifications, DisplayMessageKind::User).await;
    assert_eq!(
        app.session.lock().unwrap().history().summary(),
        "Preserved history."
    );
    assert_eq!(app.pending_user_message_count(), 1);
    worker.abort();
}

#[tokio::test]
async fn should_preserve_queued_inputs_when_same_fortress_reloads_during_restore() {
    let app = crate::app::tests::new_for_test();
    let mut notifications = app.history.subscribe(None).1;
    let loaded = LifecycleSnapshot {
        checkin: None,
        world_loaded: true,
        map_loaded: true,
        fortress_name: "Bridgedmine".to_owned(),
        session_id: Some("a".to_owned()),
        fortress_persona_id: None,
    };
    app.queue_tx
        .try_send_lifecycle(LifecycleEvent::Snapshot(loaded.clone()))
        .unwrap();
    app.queue_tx
        .try_send_chat_state_loaded(1, "a".to_owned(), Err("RPC error: Failure".to_owned()))
        .unwrap();
    let worker = tokio::spawn(app.clone().run_companion_worker());
    let _ = recv_kind(&mut notifications, DisplayMessageKind::Warning).await;
    app.queue_tx
        .try_send(ExternalEvent::UserInput {
            text: "Keep this message".to_owned(),
            session_id: Some("a".to_owned()),
        })
        .unwrap();
    app.queue_tx
        .try_send_lifecycle(LifecycleEvent::Snapshot(LifecycleSnapshot {
            checkin: None,
            world_loaded: false,
            map_loaded: false,
            fortress_name: String::new(),
            session_id: None,
            fortress_persona_id: None,
        }))
        .unwrap();
    app.queue_tx
        .try_send_lifecycle(LifecycleEvent::Snapshot(loaded))
        .unwrap();
    app.queue_tx
        .try_send_chat_state_loaded(2, "a".to_owned(), Ok(None))
        .unwrap();
    let _ = recv_kind(&mut notifications, DisplayMessageKind::User).await;

    assert_eq!(app.pending_user_message_count(), 1);
    worker.abort();
}

#[tokio::test]
async fn should_not_warn_about_restore_failure_when_lifecycle_recheck_finds_unload() {
    let app = crate::app::tests::new_for_test();
    let mut notifications = app.history.subscribe(None).1;
    app.queue_tx
        .try_send_lifecycle(LifecycleEvent::Snapshot(LifecycleSnapshot {
            checkin: None,
            world_loaded: true,
            map_loaded: true,
            fortress_name: "Bridgedmine".to_owned(),
            session_id: Some("a".to_owned()),
            fortress_persona_id: None,
        }))
        .unwrap();
    app.queue_tx
        .try_send_chat_restore_lifecycle(
            1,
            "a".to_owned(),
            LifecycleSnapshot {
                checkin: None,
                world_loaded: false,
                map_loaded: false,
                fortress_name: String::new(),
                session_id: None,
                fortress_persona_id: None,
            },
        )
        .unwrap();
    app.queue_tx
        .try_send_chat_state_loaded(1, "a".to_owned(), Err("RPC error: Failure".to_owned()))
        .unwrap();
    let worker = tokio::spawn(app.clone().run_companion_worker());
    let _ = recv_kind(&mut notifications, DisplayMessageKind::Status).await;
    let status = recv_kind(&mut notifications, DisplayMessageKind::Status).await;
    assert_eq!(status.explicit_text(), "No world is loaded.");
    tokio::task::yield_now().await;

    assert!(app
        .history
        .subscribe_from(None)
        .backlog
        .iter()
        .all(|(_, message)| message.kind() != DisplayMessageKind::Warning));
    worker.abort();
}

#[tokio::test]
async fn should_ignore_lifecycle_recheck_from_an_older_fortress_restore() {
    let app = crate::app::tests::new_for_test();
    let mut notifications = app.history.subscribe(None).1;
    for (name, session_id) in [("First", "a"), ("Second", "b")] {
        app.queue_tx
            .try_send_lifecycle(LifecycleEvent::Snapshot(LifecycleSnapshot {
                checkin: None,
                world_loaded: true,
                map_loaded: true,
                fortress_name: name.to_owned(),
                session_id: Some(session_id.to_owned()),
                fortress_persona_id: None,
            }))
            .unwrap();
    }
    app.queue_tx
        .try_send_chat_restore_lifecycle(
            1,
            "a".to_owned(),
            LifecycleSnapshot {
                checkin: None,
                world_loaded: false,
                map_loaded: false,
                fortress_name: String::new(),
                session_id: None,
                fortress_persona_id: None,
            },
        )
        .unwrap();
    app.queue_tx
        .try_send_chat_state_loaded(2, "b".to_owned(), Ok(None))
        .unwrap();
    let worker = tokio::spawn(app.clone().run_companion_worker());
    loop {
        let status = recv_kind(&mut notifications, DisplayMessageKind::Status).await;
        if status.explicit_text() == "No saved companion chat state was found for this fortress." {
            break;
        }
    }

    assert_eq!(app.lifecycle().state, LifecycleState::MapLoaded);
    assert_eq!(app.lifecycle().session_id.as_deref(), Some("b"));
    worker.abort();
}

#[test]
fn should_reject_invalid_saved_history_without_starting_a_fresh_session() {
    let app = crate::app::tests::new_for_test();
    app.update_lifecycle(
        true,
        true,
        Some("Bridgedmine".to_owned()),
        Some("a".to_owned()),
    );
    app.lifecycle_generation.store(1, Ordering::Relaxed);

    let restored = app.finish_chat_restore(
        1,
        "a",
        Ok(Some(LoadedChatState {
            state: "invalid".to_owned(),
            saved_at: None,
            newly_initialized: false,
            game: GameObservation::default(),
        })),
        true,
    );

    assert!(!restored);
    assert_eq!(app.pending_user_message_count(), 0);
}

#[tokio::test]
async fn notification_history_replays_then_streams_live() {
    let app = crate::app::tests::new_for_test();
    let notifier = app.notifier();
    notifier.notify(DisplayMessage::new(DisplayMessageKind::Status, "first"));
    notifier.notify(DisplayMessage::new(DisplayMessageKind::User, "hello"));
    notifier.notify(DisplayMessage::new(
        DisplayMessageKind::Diagnostic,
        "/tools",
    ));
    notifier.notify(DisplayMessage::new(DisplayMessageKind::Companion, "**hi**"));
    for _ in 0..50 {
        if app.history.subscribe(None).0.len() == 4 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    let (backlog, mut live) = app.history.subscribe(None);
    assert_eq!(backlog.len(), 4);
    assert_eq!(backlog[0].1.kind(), DisplayMessageKind::Status);
    assert_eq!(backlog[1].1.kind(), DisplayMessageKind::User);
    assert_eq!(backlog[2].1.kind(), DisplayMessageKind::Diagnostic);
    assert_eq!(backlog[3].1.kind(), DisplayMessageKind::Companion);
    assert_eq!(
        app.history.display_history_markdown(|_| true, true),
        "**Status:**\n\nfirst\n\n**You:**\n\nhello\n\n**Diagnostic:**\n\n/tools\n\n**Companion:**\n\n**hi**"
    );
    notifier.notify(DisplayMessage::new(DisplayMessageKind::Warning, "third"));
    assert_eq!(
        live.recv().await.unwrap(),
        HistoryEvent::Added(5, DisplayMessage::new(DisplayMessageKind::Warning, "third"))
    );

    let (resumed, _) = app.history.subscribe(Some(4));
    assert_eq!(resumed.len(), 1);
    assert_eq!(resumed[0].1.kind(), DisplayMessageKind::Warning);
}

use axum::{
    body::Body,
    http::{header, Request as HttpRequest, StatusCode},
};
use tower::ServiceExt;

#[tokio::test]
async fn web_chat_input_is_enqueued_as_user_input() {
    let app = crate::app::tests::new_for_test();
    let response = crate::web::router(app.clone(), 3000)
        .oneshot(
            HttpRequest::builder()
                .method("POST")
                .uri("/chat")
                .header(header::HOST, "127.0.0.1:3000")
                .header(header::ORIGIN, "http://127.0.0.1:3000")
                .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
                .body(Body::from("message=hello+Companion"))
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::OK);
    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    assert!(String::from_utf8_lossy(&body).contains("hx-swap-oob"));
    assert_eq!(
        test_recv_event(&app).await.unwrap(),
        ExternalEvent::UserInput {
            text: "hello Companion".to_owned(),
            session_id: None,
        }
    );
}

#[tokio::test]
async fn worker_runs_chat_commands_without_involving_the_ai() {
    let app = crate::app::tests::new_for_test();
    let mut notifier = app.history.subscribe(None).1;
    let queue_tx = app.queue_tx.clone();
    let worker = tokio::spawn(app.clone().run_companion_worker());
    for text in ["/call no_such_tool a=1", "/bogus"] {
        queue_tx
            .try_send(ExternalEvent::UserInput {
                text: text.to_owned(),
                session_id: None,
            })
            .unwrap();
    }

    let call = recv_added(&mut notifier).await.1;
    assert_eq!(call.kind(), DisplayMessageKind::Diagnostic);
    assert!(
        call.explicit_text().contains("/call no_such_tool"),
        "{call:?}"
    );
    let error = recv_added(&mut notifier).await.1;
    assert_eq!(error.kind(), DisplayMessageKind::Diagnostic);
    assert!(
        error.explicit_text().contains("Unknown tool: no_such_tool"),
        "{error:?}"
    );
    let call = recv_added(&mut notifier).await.1;
    assert_eq!(call.kind(), DisplayMessageKind::Diagnostic);
    assert!(call.explicit_text().contains("/bogus"), "{call:?}");
    let error = recv_added(&mut notifier).await.1;
    assert_eq!(error.kind(), DisplayMessageKind::Diagnostic);
    assert!(
        error
            .explicit_text()
            .contains("Unknown chat command: /bogus"),
        "{error:?}"
    );
    assert!(app.pending_user_message_count() == 0);
    worker.abort();
}

#[tokio::test]
async fn player_note_commands_enqueue_the_combined_state_without_reusing_deleted_ids() {
    let app = crate::app::tests::new_for_test();
    app.update_lifecycle(
        true,
        true,
        Some("Test fortress".to_owned()),
        Some("test-session".to_owned()),
    );

    app.handle_external_event(ExternalEvent::UserInput {
        text: "/remember Finish the west wall.".to_owned(),
        session_id: Some("test-session".to_owned()),
    })
    .await;
    let ExternalEvent::ChatStateSaveRequested(first_save) = test_try_recv_event(&app).unwrap()
    else {
        panic!("remember should request a save");
    };
    assert_eq!(first_save.state.next_note_id, 2);
    assert_eq!(
        first_save.state.notes.find("n1").map(|note| note.text()),
        Some("Finish the west wall.")
    );

    app.handle_external_event(ExternalEvent::UserInput {
        text: "/forget n1".to_owned(),
        session_id: Some("test-session".to_owned()),
    })
    .await;
    let ExternalEvent::ChatStateSaveRequested(second_save) = test_try_recv_event(&app).unwrap()
    else {
        panic!("forget should request a save");
    };
    assert_eq!(second_save.state.next_note_id, 2);
    assert!(second_save.state.notes.find("n1").is_none());
}

#[tokio::test]
async fn should_isolate_note_ids_when_a_stale_turn_outlives_a_fortress() {
    let app = crate::app::tests::new_for_test();
    app.update_lifecycle(true, true, None, Some("a".to_owned()));
    let old_allocator = app.next_note_id.lock().unwrap().clone();
    let mut old_workspace =
        crate::notes::NoteWorkspace::new(crate::notes::Notes::default(), old_allocator);

    app.handle_external_event(ExternalEvent::Lifecycle(LifecycleEvent::Snapshot(
        LifecycleSnapshot {
            checkin: None,
            world_loaded: true,
            map_loaded: true,
            fortress_name: "New fortress".to_owned(),
            session_id: Some("b".to_owned()),
            fortress_persona_id: None,
        },
    )))
    .await;
    old_workspace.create("old".to_owned()).unwrap();

    assert_eq!(app.allocate_note_id().unwrap(), "n1");
}

#[tokio::test]
async fn pending_ai_inputs_carry_the_ids_of_their_notifications() {
    let app = crate::app::tests::new_for_test();
    app.update_lifecycle(true, true, None, Some("a".to_owned()));
    let mut notifications = app.history.subscribe(None).1;
    let queue_tx = app.queue_tx.clone();
    let worker = tokio::spawn(app.clone().run_companion_worker());
    queue_tx
        .try_send(ExternalEvent::UrgentAnnouncement {
            session_id: "a".to_owned(),
            id: 42,
        })
        .unwrap();
    queue_tx
        .try_send(ExternalEvent::UserInput {
            text: "hello".to_owned(),
            session_id: Some("a".to_owned()),
        })
        .unwrap();
    let (user_id, user) = recv_added(&mut notifications).await;
    assert_eq!(user.kind(), DisplayMessageKind::User);
    let states = input_states(&app);
    assert_eq!(states, vec![(user_id, InputState::Pending)]);
    worker.abort();
}

/// The input state of each recorded notification that is an AI input.
fn input_states(app: &CompanionApp) -> Vec<(u64, InputState)> {
    app.history
        .subscribe(None)
        .0
        .into_iter()
        .filter_map(|(id, message)| message.input_state().map(|state| (id, state)))
        .collect()
}

#[tokio::test]
async fn inputs_are_pending_until_an_ai_turn_takes_them() {
    let app = crate::app::tests::new_for_test();
    let mut notifications = app.history.subscribe(None).1;
    let queue_tx = app.queue_tx.clone();
    let worker = tokio::spawn(app.clone().run_companion_worker());
    queue_tx
        .try_send(ExternalEvent::UserInput {
            text: "hello".to_owned(),
            session_id: None,
        })
        .unwrap();
    let (user_id, _) = recv_added(&mut notifications).await;

    // No configuration: the turn never starts, so nothing leaves Pending.
    let mut chat_state = app.subscribe_chat_state();
    chat_state
        .wait_for(|state| *state == ChatState::Blocked)
        .await
        .unwrap();
    assert_eq!(input_states(&app), vec![(user_id, InputState::Pending)]);
    worker.abort();
}

#[tokio::test]
async fn should_attach_automatic_prompt_text_when_a_user_turn_starts() {
    use genai::adapter::AdapterKind;

    let app = crate::app::tests::new_for_test();
    // No API key is saved, so the turn starts and then fails without network
    // traffic after its prompt has been built.
    let configuration = app
        .ai
        .configurations
        .create(
            "Failing",
            AdapterKind::Anthropic,
            "model",
            "https://api.anthropic.com/",
            "text",
        )
        .unwrap();
    app.ai
        .configurations
        .set_active(Some(&configuration.id))
        .unwrap();
    let queue_tx = app.queue_tx.clone();
    let worker = tokio::spawn(app.clone().run_companion_worker());
    let mut chat_state = app.subscribe_chat_state();
    queue_tx
        .try_send(ExternalEvent::UserInput {
            text: "hello".to_owned(),
            session_id: None,
        })
        .unwrap();

    chat_state
        .wait_for(|state| *state == ChatState::Blocked)
        .await
        .unwrap();

    let backlog = app.history.subscribe(None).0;
    let user = backlog
        .iter()
        .map(|(_, message)| message)
        .find(|message| message.kind() == DisplayMessageKind::User)
        .expect("user request notification");
    assert_eq!(user.explicit_text(), "hello");
    assert!(user.automatic_prefix().starts_with("Game state: "));
    assert!(user.automatic_prefix().ends_with("Player messages:\n\n"));
    assert_eq!(user.automatic_suffix(), "");
    worker.abort();
}

#[tokio::test]
async fn a_failed_turn_returns_its_inputs_to_pending() {
    use genai::adapter::AdapterKind;

    let app = crate::app::tests::new_for_test();
    // No API key is saved for this configuration, so the turn starts and
    // then fails without any network traffic.
    let configuration = app
        .ai
        .configurations
        .create(
            "Failing",
            AdapterKind::Anthropic,
            "model",
            "https://api.anthropic.com/",
            "text",
        )
        .unwrap();
    app.ai
        .configurations
        .set_active(Some(&configuration.id))
        .unwrap();
    let queue_tx = app.queue_tx.clone();
    let worker = tokio::spawn(app.clone().run_companion_worker());
    let mut chat_state = app.subscribe_chat_state();
    queue_tx
        .try_send(ExternalEvent::UserInput {
            text: "hello".to_owned(),
            session_id: None,
        })
        .unwrap();

    chat_state
        .wait_for(|state| *state == ChatState::Blocked)
        .await
        .unwrap();

    let states = input_states(&app);
    assert_eq!(states.len(), 1);
    assert_eq!(states[0].1, InputState::Pending);
    assert_eq!(app.rollback_floor(), Some(NotificationId(states[0].0)));
    worker.abort();
}

#[tokio::test]
async fn web_chat_rejects_cross_origin_request() {
    let app = crate::app::tests::new_for_test();
    let response = crate::web::router(app.clone(), 3000)
        .oneshot(
            HttpRequest::builder()
                .method("POST")
                .uri("/chat")
                .header(header::HOST, "127.0.0.1:3000")
                .header(header::ORIGIN, "https://attacker.example")
                .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
                .body(Body::from("message=should+not+be+accepted"))
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    assert!(test_try_recv_event(&app).is_err());
}

#[tokio::test]
async fn management_routes_reject_cross_origin_requests() {
    let app = crate::app::tests::new_for_test();
    let router = crate::web::router(app.clone(), 3000);
    let settings_response = router
        .oneshot(
            HttpRequest::builder()
                .method("POST")
                .uri("/management/models")
                .header(header::HOST, "127.0.0.1:3000")
                .header(header::ORIGIN, "https://attacker.example")
                .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
                .body(Body::from("draft=%7B%7D&action=apply"))
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(settings_response.status(), StatusCode::FORBIDDEN);
    assert!(test_try_recv_event(&app).is_err());
}

#[tokio::test]
async fn rollback_route_rejects_cross_origin_requests() {
    let app = crate::app::tests::new_for_test();
    let router = crate::web::router(app.clone(), 3000);
    let response = router
        .oneshot(
            HttpRequest::builder()
                .method("POST")
                .uri("/rollback/1")
                .header(header::HOST, "127.0.0.1:3000")
                .header(header::ORIGIN, "https://attacker.example")
                .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
                .body(Body::from("message=hi"))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn rollback_recovers_a_queued_request_then_rejects_the_same_target() {
    let app = crate::app::tests::new_for_test();
    // No active configuration, so the request stays queued instead of the AI
    // being asked anything.
    let mut notifications = app.history.subscribe(None).1;
    let worker = tokio::spawn(app.clone().run_companion_worker());
    app.queue_tx
        .try_send(ExternalEvent::UserInput {
            text: "hello".to_owned(),
            session_id: None,
        })
        .unwrap();

    let (id, _) = recv_added(&mut notifications).await;
    let editor = app
        .rollback(NotificationId(id), "typed".to_owned())
        .unwrap();
    assert_eq!(editor, "hello\n\n\ntyped");

    // The input is gone, so the same target is no longer eligible.
    assert!(app
        .rollback(NotificationId(id), "typed".to_owned())
        .is_err());
    worker.abort();
}

#[tokio::test]
async fn management_api_supports_rename_and_delete() {
    let app = crate::app::tests::new_for_test();
    let configurations = &app.ai.configurations;
    let create = |name: &str| {
        configurations
            .create(
                name,
                genai::adapter::AdapterKind::OpenAI,
                "gpt-test",
                "https://api.openai.com/v1/",
                "Use the provided evidence.",
            )
            .unwrap()
            .id
    };
    let first_id = create("Primary");
    let second_id = create("Secondary");
    configurations.set_active(Some(&second_id)).unwrap();
    let snapshot = configurations
        .management_snapshot(crate::ai_config::ManagementKind::Models)
        .unwrap();
    let mut draft = serde_json::to_value(snapshot.rows).unwrap();
    draft["baseline"] = snapshot.baseline.into();
    draft["rows"][0]["name"] = "Renamed".into();
    draft["rows"][1]["deleted"] = true.into();
    let body = url::form_urlencoded::Serializer::new(String::new())
        .append_pair("draft", &draft.to_string())
        .append_pair("action", "apply")
        .finish();

    let response = crate::web::router(app.clone(), 3000)
        .oneshot(
            HttpRequest::builder()
                .method("POST")
                .uri("/management/models")
                .header(header::HOST, "127.0.0.1:3000")
                .header(header::ORIGIN, "http://127.0.0.1:3000")
                .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
                .body(Body::from(body))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        configurations.try_get(&first_id).unwrap().unwrap().name,
        "Renamed"
    );
    assert!(configurations.try_get(&second_id).unwrap().is_none());
}

#[tokio::test]
async fn provider_catalog_route_returns_setup_presets_without_configuration_ids() {
    let app = crate::app::tests::new_for_test();
    let response = crate::web::router(app.clone(), 3000)
        .oneshot(
            HttpRequest::builder()
                .uri("/api/provider-presets")
                .header(header::HOST, "127.0.0.1:3000")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body = axum::body::to_bytes(response.into_body(), 32_768)
        .await
        .unwrap();
    let presets: serde_json::Value = serde_json::from_slice(&body).unwrap();
    let presets = presets.as_array().unwrap();
    let openai_chat = presets
        .iter()
        .find(|preset| preset["name"] == "OpenAI: Chat Completions API")
        .unwrap();
    let openai_responses = presets
        .iter()
        .find(|preset| preset["name"] == "OpenAI: Responses API")
        .unwrap();
    let anthropic = presets
        .iter()
        .find(|preset| preset["name"] == "Anthropic")
        .unwrap();
    let deepseek_chat = presets
        .iter()
        .find(|preset| preset["name"] == "DeepSeek: Chat Completions API")
        .unwrap();
    let deepseek_anthropic = presets
        .iter()
        .find(|preset| preset["name"] == "DeepSeek: Anthropic API")
        .unwrap();
    assert_eq!(openai_chat["adapter_kind"], "OpenAI");
    assert_eq!(openai_responses["adapter_kind"], "OpenAIResp");
    assert!(openai_chat["api_url"].is_string());
    assert_eq!(openai_chat["discovery_url"], "");
    assert_eq!(openai_chat["discovery_protocol"], "");
    assert_eq!(anthropic["api_url"], "https://api.anthropic.com/v1/");
    assert_eq!(anthropic["discovery_url"], "");
    assert_eq!(anthropic["discovery_protocol"], "");
    assert_eq!(deepseek_chat["discovery_url"], "");
    assert_eq!(deepseek_chat["discovery_protocol"], "");
    assert!(presets.iter().all(|preset| preset["notes"]
        .as_str()
        .is_some_and(|notes| !notes.is_empty())));
    assert_eq!(
        deepseek_anthropic["discovery_url"],
        "https://api.deepseek.com/models"
    );
    assert_eq!(deepseek_anthropic["discovery_protocol"], "OpenAI");
    assert!(openai_chat.get("models").is_none());
    assert!(openai_chat.get("id").is_none());
}

#[tokio::test]
async fn model_discovery_should_return_live_models_as_form_suggestions() {
    use axum::{routing::get, Json, Router};
    use tokio::net::TcpListener;

    async fn models() -> Json<serde_json::Value> {
        Json(serde_json::json!({"data": [{"id": "live-local-model"}]}))
    }

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/v1/", listener.local_addr().unwrap());
    let server = tokio::spawn(async move {
        axum::serve(listener, Router::new().route("/v1/models", get(models)))
            .await
            .unwrap();
    });
    let app = crate::app::tests::new_for_test();
    let provider_id = app
        .ai
        .configurations
        .create_provider("Local", genai::adapter::AdapterKind::OpenAI, &url)
        .unwrap();

    let response = crate::web::router(app.clone(), 3000)
        .oneshot(
            HttpRequest::builder()
                .method("POST")
                .uri("/fragments/ai-configurations/new/models")
                .header(header::HOST, "127.0.0.1:3000")
                .header(header::ORIGIN, "http://127.0.0.1:3000")
                .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
                .body(Body::from(format!("provider_id={provider_id}")))
                .unwrap(),
        )
        .await
        .unwrap();
    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    server.abort();

    assert!(String::from_utf8_lossy(&body).contains("value=\"live-local-model\""));
}

#[tokio::test]
async fn chat_without_api_key_retains_pending_context_after_failure() {
    let app = crate::app::tests::new_for_test();
    let config = app
        .ai
        .configurations
        .create(
            "test config",
            genai::adapter::AdapterKind::OpenAI,
            "test-model",
            "https://api.openai.com/v1/",
            "Test Persona instructions.",
        )
        .unwrap();
    app.ai.configurations.set_active(Some(&config.id)).unwrap();
    app.update_lifecycle(true, true, None, Some("a".to_owned()));
    let (_, mut notifications_rx) = app.history.subscribe(None);
    app.submit_urgent_announcement("a", 42).unwrap();
    app.queue_tx
        .try_send(ExternalEvent::UserInput {
            text: "What happened?".to_owned(),
            session_id: Some("a".to_owned()),
        })
        .unwrap();
    let worker = tokio::spawn(app.clone().run_companion_worker());

    let failure = recv_kind(&mut notifications_rx, DisplayMessageKind::Warning).await;
    if !failure.explicit_text().contains("AI request failed") {
        println!("Expected AI request failure, got: {:?}", failure);
    }
    assert!(failure.explicit_text().contains("AI request failed"));
    let conversation = app.pending_report_count();
    assert_eq!(conversation, 1);
    let conversation = app.pending_user_message_count();
    assert_eq!(conversation, 1);
    worker.abort();
}

fn sample_event() -> ExternalEvent {
    ExternalEvent::UrgentAnnouncement {
        session_id: "a".to_owned(),
        id: 42,
    }
}

#[tokio::test]
async fn should_log_received_game_announcements_at_debug_level() {
    use std::io::Write;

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
    let writer = output.clone();
    let subscriber = tracing_subscriber::fmt()
        .without_time()
        .with_ansi(false)
        .with_max_level(tracing::Level::DEBUG)
        .with_writer(move || Writer(writer.clone()))
        .finish();
    let app = crate::app::tests::new_for_test();
    app.update_lifecycle(true, true, None, Some("a".to_owned()));
    tracing::subscriber::with_default(subscriber, || {
        app.submit_urgent_announcement("a", 42).unwrap()
    });
    let trace = String::from_utf8(output.lock().unwrap().clone()).unwrap();
    assert!(trace.contains("DEBUG") && trace.contains("Received urgent announcement"));
    assert!(trace.contains("announcement_id=42"));
}

#[tokio::test(start_paused = true)]
async fn urgent_announcements_trigger_an_immediate_turn_then_pause_automatic_turns_on_failure() {
    let app = crate::app::tests::new_for_test();
    app.update_lifecycle(true, true, None, Some("a".to_owned()));
    let config = app
        .ai
        .configurations
        .create(
            "test config",
            genai::adapter::AdapterKind::OpenAI,
            "test-model",
            "https://api.openai.com/v1/",
            "Test Persona instructions.",
        )
        .unwrap();
    app.ai.configurations.set_active(Some(&config.id)).unwrap();
    let mut notifications = app.history.subscribe(None).1;
    app.event_turns
        .store(true, std::sync::atomic::Ordering::Relaxed);
    let worker = tokio::spawn(app.clone().run_companion_worker());
    app.queue_tx.try_send(sample_event()).unwrap();

    let started = Instant::now();
    let failure = recv_kind(&mut notifications, DisplayMessageKind::Warning).await;
    assert!(
        failure.explicit_text().contains("AI request failed"),
        "{failure:?}"
    );
    assert_eq!(started.elapsed(), Duration::ZERO);

    // Automatic turns stay paused after the failure, however long we wait.
    let quiet = tokio::time::timeout(Duration::from_secs(90), notifications.recv()).await;
    assert!(quiet.is_err(), "unexpected notification: {quiet:?}");
    assert_eq!(app.pending_report_count(), 1);
    let messages = app.history.subscribe_from(None).backlog;
    let automatic = messages
        .iter()
        .position(|(_, message)| message.kind() == DisplayMessageKind::Automatic)
        .expect("automatic prompt card");
    assert!(messages[automatic]
        .1
        .automatic_prefix()
        .contains("through ID 42"));
    assert_eq!(messages[automatic].1.explicit_text(), "");
    let warning = messages
        .iter()
        .position(|(_, message)| message.kind() == DisplayMessageKind::Warning)
        .expect("failure warning");
    assert!(automatic < warning);
    worker.abort();
}

#[tokio::test(start_paused = true)]
async fn automatic_turns_are_off_by_default() {
    let app = crate::app::tests::new_for_test();
    app.update_lifecycle(true, true, None, Some("a".to_owned()));
    app.ai
        .configurations
        .create(
            "test config",
            genai::adapter::AdapterKind::OpenAI,
            "test-model",
            "https://api.openai.com/v1/",
            "Test Persona instructions.",
        )
        .unwrap();
    let mut notifications = app.history.subscribe(None).1;
    let worker = tokio::spawn(app.clone().run_companion_worker());
    app.queue_tx.try_send(sample_event()).unwrap();
    let quiet = tokio::time::timeout(Duration::from_secs(90), notifications.recv()).await;
    assert!(quiet.is_err(), "unexpected notification: {quiet:?}");
    worker.abort();
}

#[tokio::test(start_paused = true)]
async fn periodic_checks_stay_silent_without_an_ai_configuration() {
    let app = crate::app::tests::new_for_test();
    let mut notifications = app.history.subscribe(None).1;
    let worker = tokio::spawn(app.run_companion_worker());
    let quiet = tokio::time::timeout(Duration::from_secs(90), notifications.recv()).await;
    assert!(quiet.is_err(), "unexpected notification: {quiet:?}");
    worker.abort();
}

#[test]
fn should_not_retry_paused_announcements_when_checkin_settings_are_unchanged() {
    use tracing_subscriber::prelude::*;

    let app = new_for_test();
    let config = app
        .ai
        .configurations
        .create(
            "test config",
            genai::adapter::AdapterKind::OpenAI,
            "test-model",
            "http://localhost/",
            "Test persona.",
        )
        .unwrap();
    app.ai.configurations.set_active(Some(&config.id)).unwrap();
    app.update_lifecycle(true, true, Some("Test fortress".into()), Some("a".into()));
    set_event_turns(&app, true);
    app.set_paused(true);

    let history = NotificationHistory::new();
    let layer = crate::user_events::UserEventLayer::new(Notifier::new(history.clone()));
    tracing::subscriber::with_default(tracing_subscriber::registry().with(layer), || {
        app.dispatch(|session, context| session.urgent_announcement(context, 42));
        let settings = CheckinSettings {
            interval: None,
            revision: 1,
            event_turns: false,
            event_revision: 0,
        };
        app.apply_checkin_settings("a", settings.clone());
        app.apply_checkin_settings("a", settings);
    });

    let messages = history.subscribe_from(None).backlog;
    assert_eq!(messages.len(), 1);
    assert_eq!(
        messages[0].1.explicit_text(),
        "DEBUG: AI turn deferred after urgent announcement: Companion is paused"
    );
    assert_eq!(app.pending_report_count(), 1);
}

#[test]
fn should_reject_stale_check_ins_and_deduplicate_retries() {
    let app = crate::app::tests::new_for_test();
    app.update_lifecycle(true, true, Some("Test fortress".into()), Some("a".into()));
    app.apply_checkin_settings(
        "a",
        CheckinSettings {
            interval: Some(1200),
            revision: 1,
            event_turns: false,
            event_revision: 0,
        },
    );
    assert!(app
        .submit_checkin("a", 1, 100, "00250-01-01F02:00:00".into())
        .is_ok());
    assert!(app
        .submit_checkin("a", 1, 100, "00250-01-01F02:00:00".into())
        .is_ok());
    let mut receiver = app.normal_event_receiver.lock().unwrap();
    assert!(receiver.as_mut().unwrap().try_recv().is_ok());
    assert!(receiver.as_mut().unwrap().try_recv().is_err());
    drop(receiver);
    app.apply_checkin_settings(
        "a",
        CheckinSettings {
            interval: None,
            revision: 2,
            event_turns: false,
            event_revision: 0,
        },
    );
    app.apply_checkin_settings(
        "a",
        CheckinSettings {
            interval: Some(1200),
            revision: 1,
            event_turns: false,
            event_revision: 0,
        },
    );
    assert!(!app.periodic_turns_enabled());
    assert!(app
        .submit_checkin("a", 1, 101, "00250-01-01F02:01:12".into())
        .is_err());
    app.update_lifecycle(true, true, None, Some("b".into()));
    assert!(app
        .submit_checkin("a", 2, 102, "00250-01-01F02:02:24".into())
        .is_err());
}

#[test]
fn should_keep_current_checkin_settings_when_same_session_snapshot_omits_them() {
    let app = crate::app::tests::new_for_test();
    app.update_lifecycle(true, true, Some("Test fortress".into()), Some("a".into()));
    app.apply_checkin_settings(
        "a",
        CheckinSettings {
            interval: Some(1200),
            revision: 1,
            event_turns: false,
            event_revision: 0,
        },
    );
    app.update_lifecycle_snapshot(LifecycleSnapshot {
        world_loaded: true,
        map_loaded: true,
        fortress_name: "Test fortress".into(),
        session_id: Some("a".into()),
        fortress_persona_id: None,
        checkin: None,
    });
    assert!(app
        .submit_checkin("a", 1, 100, "00250-01-01F02:00:00".into())
        .is_ok());
}

#[test]
fn should_clear_checkin_settings_when_a_different_session_omits_them() {
    let app = crate::app::tests::new_for_test();
    app.update_lifecycle(true, true, Some("Test fortress".into()), Some("a".into()));
    app.apply_checkin_settings(
        "a",
        CheckinSettings {
            interval: Some(1200),
            revision: 1,
            event_turns: false,
            event_revision: 0,
        },
    );
    app.update_lifecycle_snapshot(LifecycleSnapshot {
        world_loaded: true,
        map_loaded: true,
        fortress_name: "Other fortress".into(),
        session_id: Some("b".into()),
        fortress_persona_id: None,
        checkin: None,
    });
    assert!(app.checkin_settings.borrow().is_none());
}

#[test]
fn should_keep_newer_urgent_setting_when_an_older_snapshot_arrives() {
    let app = new_for_test();
    app.update_lifecycle(true, true, Some("Test fortress".into()), Some("a".into()));
    app.apply_checkin_settings(
        "a",
        CheckinSettings {
            interval: None,
            revision: 1,
            event_turns: true,
            event_revision: 2,
        },
    );
    app.apply_checkin_settings(
        "a",
        CheckinSettings {
            interval: Some(1200),
            revision: 2,
            event_turns: false,
            event_revision: 1,
        },
    );
    let settings = app.checkin_settings.borrow().clone().unwrap().settings;
    assert!(settings.event_turns);
    assert_eq!(settings.interval, Some(1200));
    assert!(app.event_turns_enabled());
}

#[test]
fn should_disable_urgent_responses_when_a_new_fortress_has_no_settings() {
    let app = new_for_test();
    app.update_lifecycle(true, true, Some("First".into()), Some("a".into()));
    app.apply_checkin_settings(
        "a",
        CheckinSettings {
            interval: None,
            revision: 0,
            event_turns: true,
            event_revision: 1,
        },
    );
    app.update_lifecycle_snapshot(LifecycleSnapshot {
        world_loaded: true,
        map_loaded: true,
        fortress_name: "Second".into(),
        session_id: Some("b".into()),
        fortress_persona_id: None,
        checkin: None,
    });
    assert!(!app.event_turns_enabled());
}

#[tokio::test]
async fn should_prioritize_player_input_without_starving_a_queued_orientation() {
    use tracing_subscriber::prelude::*;

    let app = new_for_test();
    let config = app
        .ai
        .configurations
        .create(
            "test config",
            genai::adapter::AdapterKind::OpenAI,
            "test-model",
            "http://localhost/",
            "Test persona.",
        )
        .unwrap();
    app.ai.configurations.set_active(Some(&config.id)).unwrap();
    app.update_lifecycle(true, true, Some("Test fortress".into()), Some("a".into()));
    app.set_paused(true);
    app.queue_tx.try_send_normal(ExternalEvent::Orient).unwrap();
    for i in 0..INTERACTIVE_BURST_LIMIT + 2 {
        app.submit_user_input(format!("message {i}")).unwrap();
    }

    let layer = crate::user_events::UserEventLayer::new(Notifier::new(app.history.clone()))
        .with_filter(tracing_subscriber::filter::LevelFilter::DEBUG);
    let subscriber = tracing_subscriber::registry().with(layer);
    let _guard = tracing::subscriber::set_default(subscriber);
    let worker = tokio::spawn(app.clone().run_companion_worker());
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if app.pending_user_message_count() == INTERACTIVE_BURST_LIMIT + 3 {
                break;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("queued work should be processed");
    worker.abort();

    let messages = app.history.subscribe_from(None).backlog;
    let orientation = messages
        .iter()
        .position(|(_, message)| {
            message
                .explicit_text()
                .contains("Queuing automatic fortress orientation")
        })
        .expect("orientation should be processed");
    let preceding_users = messages[..orientation]
        .iter()
        .filter(|(_, message)| message.kind() == DisplayMessageKind::User)
        .count();
    assert_eq!(preceding_users, INTERACTIVE_BURST_LIMIT);
}

#[tokio::test]
async fn should_batch_queued_game_signals_into_the_first_player_turn() {
    use axum::{routing::post, Json, Router};
    use tokio::net::TcpListener;

    let (requests, mut received) = mpsc::unbounded_channel::<serde_json::Value>();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/v1/", listener.local_addr().unwrap());
    let server = tokio::spawn(async move {
        let route = post(move |Json(body): Json<serde_json::Value>| {
            let requests = requests.clone();
            async move {
                requests.send(body).unwrap();
                Json(serde_json::json!({
                    "id": "test", "object": "chat.completion", "created": 1,
                    "model": "test-model", "choices": [{
                        "index": 0, "message": {"role": "assistant", "content": "Ready."},
                        "finish_reason": "stop"
                    }],
                    "usage": {"prompt_tokens": 1, "completion_tokens": 1, "total_tokens": 2}
                }))
            }
        });
        axum::serve(listener, Router::new().route("/v1/chat/completions", route))
            .await
            .unwrap();
    });

    let app = new_for_test();
    let profile = app
        .ai
        .configurations
        .create(
            "Test",
            genai::adapter::AdapterKind::OpenAI,
            "test-model",
            &url,
            "Test persona.",
        )
        .unwrap();
    app.ai
        .configurations
        .save_api_key(&profile.id, "test-key")
        .unwrap();
    app.ai.configurations.set_active(Some(&profile.id)).unwrap();
    app.update_lifecycle(true, true, Some("Test fortress".into()), Some("a".into()));
    app.apply_checkin_settings(
        "a",
        CheckinSettings {
            interval: Some(1200),
            revision: 2,
            event_turns: false,
            event_revision: 0,
        },
    );
    set_event_turns(&app, true);
    app.queue_tx
        .try_send_normal(ExternalEvent::UrgentAnnouncement {
            session_id: "old".into(),
            id: 999,
        })
        .unwrap();
    app.submit_urgent_announcement("a", 42).unwrap();
    app.queue_tx
        .try_send_normal(ExternalEvent::PeriodicCheckDue {
            session_id: "a".into(),
            revision: 1,
            game_date: "stale date".into(),
        })
        .unwrap();
    app.submit_checkin("a", 2, 100, "00250-01-01F02:00:00".into())
        .unwrap();
    app.submit_user_input("What happened?".into()).unwrap();

    let worker = tokio::spawn(app.clone().run_companion_worker());
    let body = tokio::time::timeout(Duration::from_secs(5), received.recv())
        .await
        .expect("player turn should reach the provider")
        .unwrap()
        .to_string();
    assert!(body.contains("What happened?"));
    assert!(body.contains("through ID 42"));
    assert!(body.contains("00250-01-01F02:00:00"));
    assert!(!body.contains("through ID 999"));
    assert!(!body.contains("stale date"));
    worker.abort();
    server.abort();
}

#[tokio::test]
async fn should_leave_signals_after_an_orientation_out_of_the_player_batch() {
    use tracing_subscriber::prelude::*;

    let app = new_for_test();
    let profile = app
        .ai
        .configurations
        .create(
            "Test",
            genai::adapter::AdapterKind::OpenAI,
            "test-model",
            "http://localhost/",
            "Test persona.",
        )
        .unwrap();
    app.ai.configurations.set_active(Some(&profile.id)).unwrap();
    app.update_lifecycle(true, true, Some("Test fortress".into()), Some("a".into()));
    app.set_paused(true);
    set_event_turns(&app, true);
    app.queue_tx.try_send_normal(ExternalEvent::Orient).unwrap();
    app.submit_urgent_announcement("a", 42).unwrap();
    app.submit_user_input("Question".into()).unwrap();
    let layer = crate::user_events::UserEventLayer::new(Notifier::new(app.history.clone()))
        .with_filter(tracing_subscriber::filter::LevelFilter::DEBUG);
    let _guard = tracing::subscriber::set_default(tracing_subscriber::registry().with(layer));
    let worker = tokio::spawn(app.clone().run_companion_worker());
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if app.pending_user_message_count() == 2 && app.pending_report_count() == 1 {
                break;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("queued work should be processed");
    worker.abort();
    let messages = app.history.subscribe_from(None).backlog;
    let player = messages
        .iter()
        .position(|(_, message)| message.kind() == DisplayMessageKind::User)
        .unwrap();
    let orientation = messages
        .iter()
        .position(|(_, message)| {
            message
                .explicit_text()
                .contains("Queuing automatic fortress orientation")
        })
        .unwrap();
    let urgent = messages
        .iter()
        .position(|(_, message)| {
            message
                .explicit_text()
                .contains("after urgent announcement")
        })
        .unwrap();
    assert!(player < orientation && orientation < urgent);
}

#[tokio::test]
async fn should_execute_a_slash_command_without_treating_it_as_a_player_turn() {
    let app = new_for_test();
    app.update_lifecycle(true, true, Some("Test fortress".into()), Some("a".into()));
    app.set_paused(true);
    app.submit_urgent_announcement("a", 42).unwrap();
    app.submit_user_input("/help".into()).unwrap();
    let worker = tokio::spawn(app.clone().run_companion_worker());
    tokio::time::timeout(Duration::from_secs(5), async {
        while app.pending_report_count() != 1 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("urgent signal should be processed");
    worker.abort();
    let messages = app.history.subscribe_from(None).backlog;
    assert!(messages.iter().any(
        |(_, message)| message.kind() == DisplayMessageKind::Diagnostic
            && message.explicit_text() == "/help"
    ));
    assert_eq!(app.pending_user_message_count(), 0);
}

#[tokio::test]
async fn should_coalesce_a_full_ingress_snapshot_with_the_player_message() {
    let app = new_for_test();
    app.update_lifecycle(true, true, Some("Test fortress".into()), Some("a".into()));
    app.set_paused(true);
    for id in 0..EVENT_QUEUE_CAPACITY {
        app.submit_urgent_announcement("a", id as i64).unwrap();
    }
    app.submit_user_input("Question".into()).unwrap();

    let worker = tokio::spawn(app.clone().run_companion_worker());
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let complete = {
                let session = app.session.lock().unwrap();
                session.pending_urgent_announcement_id() == Some(EVENT_QUEUE_CAPACITY as i64 - 1)
                    && session.pending_request_count() == 1
            };
            if complete {
                break;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("full snapshot should be coalesced");
    worker.abort();
    assert_eq!(app.pending_report_count(), 1);
}

#[test]
fn should_accept_player_input_when_the_game_signal_queue_is_full() {
    let app = new_for_test();
    for _ in 0..EVENT_QUEUE_CAPACITY {
        app.queue_tx.try_send_normal(sample_event()).unwrap();
    }
    assert!(app.submit_user_input("question".into()).is_ok());
}

#[test]
fn should_reject_urgent_announcement_from_an_obsolete_session() {
    let app = new_for_test();
    app.update_lifecycle(true, true, Some("Test fortress".into()), Some("a".into()));
    assert!(app.submit_urgent_announcement("b", 42).is_err());
    assert_eq!(test_pending_event_count(&app), 0);
}

#[test]
fn should_reject_urgent_announcement_when_the_queue_is_full() {
    let app = new_for_test();
    app.update_lifecycle(true, true, Some("Test fortress".into()), Some("a".into()));
    for _ in 0..EVENT_QUEUE_CAPACITY {
        app.queue_tx.try_send_normal(sample_event()).unwrap();
    }
    assert!(app.submit_urgent_announcement("a", 42).is_err());
    assert_eq!(test_pending_event_count(&app), EVENT_QUEUE_CAPACITY);
}

#[tokio::test]
async fn should_defer_an_accepted_check_in_while_the_game_is_unreachable() {
    let app = crate::app::tests::new_for_test();
    app.update_lifecycle(true, true, Some("Test fortress".into()), Some("a".into()));
    let settings = CheckinSettings {
        interval: Some(1200),
        revision: 1,
        event_turns: false,
        event_revision: 0,
    };
    app.apply_checkin_settings("a", settings.clone());
    app.observe_lifecycle_unreachable().unwrap();
    app.submit_checkin("a", 1, 100, "00250-01-01F02:00:00".into())
        .unwrap();
    let worker = tokio::spawn(app.clone().run_companion_worker());
    tokio::time::sleep(Duration::from_millis(20)).await;
    assert_eq!(app.lifecycle().state, LifecycleState::Unreachable);
    assert_eq!(app.session.lock().unwrap().pending_checkin_date(), None);
    app.observe_lifecycle(LifecycleSnapshot {
        world_loaded: true,
        map_loaded: true,
        fortress_name: "Test fortress".into(),
        session_id: Some("a".into()),
        fortress_persona_id: None,
        checkin: Some(settings),
    })
    .unwrap();
    tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            if app.session.lock().unwrap().pending_checkin_date() == Some("00250-01-01F02:00:00") {
                break;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("accepted check-in should survive reconnection");
    worker.abort();
}

#[tokio::test]
async fn should_defer_and_coalesce_urgent_announcements_while_the_game_is_unreachable() {
    let app = new_for_test();
    app.update_lifecycle(true, true, Some("Test fortress".into()), Some("a".into()));
    app.observe_lifecycle_unreachable().unwrap();
    app.submit_urgent_announcement("a", 10).unwrap();
    app.submit_urgent_announcement("a", 20).unwrap();
    let worker = tokio::spawn(app.clone().run_companion_worker());
    tokio::time::sleep(Duration::from_millis(20)).await;
    assert_eq!(app.lifecycle().state, LifecycleState::Unreachable);
    assert_eq!(app.pending_report_count(), 0);
    app.observe_lifecycle(LifecycleSnapshot {
        world_loaded: true,
        map_loaded: true,
        fortress_name: "Test fortress".into(),
        session_id: Some("a".into()),
        fortress_persona_id: None,
        checkin: None,
    })
    .unwrap();
    tokio::time::timeout(Duration::from_secs(2), async {
        while app.session.lock().unwrap().pending_urgent_announcement_id() != Some(20) {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("urgent announcements should survive reconnection");
    assert_eq!(app.pending_report_count(), 1);
    worker.abort();
}

#[tokio::test]
async fn should_process_queued_lifecycle_changes_before_replaying_deferred_signals() {
    let app = new_for_test();
    app.update_lifecycle(true, true, Some("Test fortress".into()), Some("a".into()));
    let settings = CheckinSettings {
        interval: Some(1200),
        revision: 1,
        event_turns: false,
        event_revision: 0,
    };
    app.apply_checkin_settings("a", settings.clone());
    app.observe_lifecycle_unreachable().unwrap();
    app.submit_urgent_announcement("a", 42).unwrap();
    app.submit_checkin("a", 1, 100, "00250-01-01F02:00:00".into())
        .unwrap();
    let worker = tokio::spawn(app.clone().run_companion_worker());
    tokio::time::timeout(Duration::from_secs(2), async {
        while app.lifecycle().state != LifecycleState::Unreachable
            || app.queue_tx.queue_tx.capacity() != EVENT_QUEUE_CAPACITY
        {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("signals should be deferred while unreachable");

    let snapshot = LifecycleSnapshot {
        world_loaded: true,
        map_loaded: true,
        fortress_name: "Test fortress".into(),
        session_id: Some("a".into()),
        fortress_persona_id: None,
        checkin: Some(settings),
    };
    let mut notifications = app.history.subscribe(None).1;
    app.observe_lifecycle(snapshot.clone()).unwrap();
    app.observe_lifecycle_unreachable().unwrap();
    tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            let message = recv_kind(&mut notifications, DisplayMessageKind::Status).await;
            if message.explicit_text() == "Lost contact with DFHack." {
                break;
            }
        }
    })
    .await
    .expect("both lifecycle changes should be processed");
    assert_eq!(app.pending_report_count(), 0);
    assert_eq!(app.session.lock().unwrap().pending_checkin_date(), None);

    app.observe_lifecycle(snapshot).unwrap();
    tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            let delivered = {
                let session = app.session.lock().unwrap();
                session.pending_urgent_announcement_id() == Some(42)
                    && session.pending_checkin_date() == Some("00250-01-01F02:00:00")
            };
            if delivered {
                break;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("deferred signals should survive until the next reconnection");
    worker.abort();
}

#[tokio::test]
async fn automatic_turn_form_rejects_stale_fortress_session() {
    let app = crate::app::tests::new_for_test();
    for body in ["session_id=stale&event_turns=on", "session_id=stale"] {
        let response = crate::web::router(app.clone(), 3000)
            .oneshot(
                HttpRequest::builder()
                    .method("PUT")
                    .uri("/api/automatic-turns")
                    .header(header::HOST, "127.0.0.1:3000")
                    .header(header::ORIGIN, "http://127.0.0.1:3000")
                    .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
                    .body(Body::from(body))
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(response.status(), StatusCode::CONFLICT, "{body}");
        assert!(!app.event_turns_enabled(), "{body}");
    }
}

#[tokio::test]
async fn main_page_prevents_caching_and_offers_the_event_toggle() {
    let app = crate::app::tests::new_for_test();
    let response = crate::web::router(app.clone(), 3000)
        .oneshot(
            HttpRequest::builder()
                .uri("/")
                .header(header::HOST, "127.0.0.1:3000")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        response.headers().get(header::CACHE_CONTROL).unwrap(),
        "no-store"
    );
    let csp = response
        .headers()
        .get(header::CONTENT_SECURITY_POLICY)
        .unwrap()
        .to_str()
        .unwrap()
        .to_owned();
    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    let html = String::from_utf8(body.to_vec()).unwrap();
    assert!(html.contains("dfcompanion status"));
    assert!(!html.contains("show-game-events"));
    assert!(!html.contains("show-ai-usage"));
    assert!(!html.contains("show-status"));
    assert!(html.contains("show-diagnostic"));
    assert!(html.contains("id=\"show-tracing\">"));
    assert!(html.contains("hx-sse:connect=\"/ui-events\""));
    assert!(html.contains("/assets/hx-sse.min.js"));
    assert!(!html.contains("marked") && !html.contains("purify"));
    let directives: Vec<_> = csp.split(';').map(str::trim).collect();
    assert!(directives.contains(&"default-src 'none'"));
    assert!(directives.contains(&"script-src 'self'"));
    assert!(directives.contains(&"img-src 'self'"));
}

#[tokio::test]
async fn htmx_scripts_are_served() {
    let app = crate::app::tests::new_for_test();
    for path in ["/assets/htmx.min.js", "/assets/hx-sse.min.js"] {
        let response = crate::web::router(app.clone(), 3000)
            .oneshot(
                HttpRequest::builder()
                    .uri(path)
                    .header(header::HOST, "127.0.0.1:3000")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK, "{path}");
    }
}

#[tokio::test]
async fn should_not_expose_legacy_plugin_endpoints() {
    let app = crate::app::tests::new_for_test();
    for path in [
        "/api/plugin/events",
        "/api/plugin/urgent-announcement",
        "/api/plugin/checkin",
        "/api/plugin/lifecycle",
    ] {
        let response = crate::web::router(app.clone(), 3000)
            .oneshot(
                HttpRequest::builder()
                    .method("POST")
                    .uri(path)
                    .header(header::HOST, "127.0.0.1:3000")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::NOT_FOUND, "{path}");
    }
}
