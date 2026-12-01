use tracing::{
    field::{Field, Visit},
    Event, Subscriber,
};
use tracing_subscriber::{layer::Context, registry::LookupSpan, Layer};

use crate::notifications::{DisplayMessage, DisplayMessageKind, Notifier};

/// Converts tracing events into UI notifications.
pub struct UserEventLayer {
    notifier: Notifier,
}

impl UserEventLayer {
    pub fn new(notifier: Notifier) -> Self {
        Self { notifier }
    }
}

impl<S> Layer<S> for UserEventLayer
where
    S: Subscriber + for<'lookup> LookupSpan<'lookup>,
{
    fn on_event(&self, event: &Event<'_>, _context: Context<'_, S>) {
        if event.metadata().target() == crate::telemetry::TARGET {
            return;
        }
        let mut message = EventMessage::default();
        event.record(&mut message);
        let Some(text) = message.text else {
            return;
        };
        self.notifier.notify(DisplayMessage::new(
            DisplayMessageKind::Tracing,
            format!("{}: {text}", event.metadata().level()),
        ));
    }
}

#[derive(Default)]
struct EventMessage {
    text: Option<String>,
}

impl Visit for EventMessage {
    fn record_str(&mut self, field: &Field, value: &str) {
        if field.name() == "message" {
            self.text = Some(value.to_owned());
        }
    }

    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        if field.name() == "message" {
            self.text = Some(format!("{value:?}"));
        }
    }
}

#[cfg(test)]
mod tests;
