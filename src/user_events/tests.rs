use super::*;
use crate::notifications::{NotificationHistory, NotificationId};
use tracing_subscriber::prelude::*;
use tracing_subscriber::EnvFilter;

fn with_layer() -> (UserEventLayer, NotificationHistory) {
    let history = NotificationHistory::new();
    let layer = UserEventLayer::new(Notifier::new(history.clone()));
    (layer, history)
}

#[test]
fn should_enqueue_ai_usage_events_as_tracing() {
    let (layer, history) = with_layer();
    let subscriber = tracing_subscriber::registry().with(layer);
    tracing::subscriber::with_default(subscriber, || {
        tracing::debug!(target: "dfcompanion::ai-usage", message = "debug");
        tracing::info!(target: "dfcompanion::ai-usage", message = "info");
        tracing::warn!(target: "dfcompanion::ai-usage", message = "warning");
    });
    let subscription = history.subscribe_from(None);

    assert_eq!(
        subscription.backlog,
        vec![
            (
                1,
                DisplayMessage::new(DisplayMessageKind::Tracing, "DEBUG: debug")
            ),
            (
                2,
                DisplayMessage::new(DisplayMessageKind::Tracing, "INFO: info")
            ),
            (
                3,
                DisplayMessage::new(DisplayMessageKind::Tracing, "WARN: warning")
            ),
        ]
    );
}

#[test]
fn should_enqueue_non_user_tracing_messages() {
    let (layer, history) = with_layer();
    let subscriber = tracing_subscriber::registry().with(layer);

    tracing::subscriber::with_default(subscriber, || {
        tracing::warn!(target: "dfcompanion", message = "visible warning");
    });

    assert_eq!(
        history.subscribe_from(None).backlog[0].1,
        DisplayMessage::new(DisplayMessageKind::Tracing, "WARN: visible warning")
    );
}

#[test]
fn should_prefix_tracing_messages_with_their_levels() {
    let (layer, history) = with_layer();
    let subscriber = tracing_subscriber::registry().with(layer);

    tracing::subscriber::with_default(subscriber, || {
        tracing::trace!(target: "dfcompanion", message = "trace");
        tracing::debug!(target: "dfcompanion", message = "debug");
        tracing::info!(target: "dfcompanion", message = "info");
        tracing::warn!(target: "dfcompanion", message = "warn");
        tracing::error!(target: "dfcompanion", message = "error");
    });

    let messages = history
        .subscribe_from(None)
        .backlog
        .into_iter()
        .map(|(_, message)| message)
        .collect::<Vec<_>>();
    assert_eq!(
        messages,
        vec![
            DisplayMessage::new(DisplayMessageKind::Tracing, "TRACE: trace"),
            DisplayMessage::new(DisplayMessageKind::Tracing, "DEBUG: debug"),
            DisplayMessage::new(DisplayMessageKind::Tracing, "INFO: info"),
            DisplayMessage::new(DisplayMessageKind::Tracing, "WARN: warn"),
            DisplayMessage::new(DisplayMessageKind::Tracing, "ERROR: error"),
        ]
    );
}

#[test]
fn should_enqueue_user_events_when_console_filter_is_none() {
    let (layer, history) = with_layer();
    let console = tracing_subscriber::fmt::layer()
        .with_writer(std::io::sink)
        .with_filter(EnvFilter::new("none"));
    let subscriber = tracing_subscriber::registry().with(console).with(layer);

    tracing::subscriber::with_default(subscriber, || {
        tracing::debug!(target: "dfcompanion::ai-usage", message = "visible");
    });

    assert_eq!(
        history.subscribe_from(None).backlog[0].1.kind,
        DisplayMessageKind::Tracing
    );
}

#[test]
fn should_ignore_events_without_a_message() {
    let (layer, history) = with_layer();
    let subscriber = tracing_subscriber::registry().with(layer);

    tracing::subscriber::with_default(subscriber, || {
        tracing::debug!(target: "dfcompanion", count = 1);
    });

    assert!(history.subscribe_from(None).backlog.is_empty());
}

#[test]
fn notification_ids_remain_sequential_for_user_events() {
    let (layer, history) = with_layer();
    let subscriber = tracing_subscriber::registry().with(layer);

    tracing::subscriber::with_default(subscriber, || {
        tracing::info!(target: "dfcompanion", message = "one");
        tracing::warn!(target: "dfcompanion", message = "two");
    });

    let ids = history
        .subscribe_from(None)
        .backlog
        .into_iter()
        .map(|(id, _)| NotificationId(id))
        .collect::<Vec<_>>();
    assert_eq!(ids, vec![NotificationId(1), NotificationId(2)]);
}
