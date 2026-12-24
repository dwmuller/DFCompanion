use std::time::{Duration, Instant};

use genai::{
    chat::{ChatOptions, ChatRequest, ChatResponse, StopReason},
    Client, ServiceTarget,
};
use serde_json::json;
use tokio_util::sync::CancellationToken;

use super::{TurnError, REQUEST_TIMEOUT_SECONDS};
use crate::ai_cost::{estimate_response_output_tokens, TurnCostAccumulator};
use crate::telemetry::{emit, RequestUsage};

/// One transient retry is shared by all requests in an operation. Retrying a
/// provider call never replays tools already executed by the application.
pub(super) struct Requests<'a> {
    client: Client,
    target: ServiceTarget,
    cancel: &'a CancellationToken,
    retried: bool,
    sequence: usize,
}

impl<'a> Requests<'a> {
    pub fn sequence(&self) -> usize {
        self.sequence
    }

    pub fn new(target: ServiceTarget, cancel: &'a CancellationToken) -> Result<Self, TurnError> {
        Ok(Self {
            client: Client::new()
                .map_err(|error| format!("Could not initialize the AI client: {error}"))?,
            target,
            cancel,
            retried: false,
            sequence: 0,
        })
    }

    pub async fn exec(
        &mut self,
        request: &ChatRequest,
        options: &ChatOptions,
        purpose: &str,
        estimated_input: usize,
        cost: &mut TurnCostAccumulator,
    ) -> Result<ChatResponse, TurnError> {
        let serialized_json_estimate = super::request_tokens(request);
        loop {
            if self.cancel.is_cancelled() {
                return Err(TurnError::Cancelled);
            }
            self.sequence += 1;
            let started = Instant::now();
            emit(
                "request_started",
                json!({
                    "request": self.sequence, "purpose": purpose,
                    "estimated_input": estimated_input,
                    "output_limit": options.max_tokens,
                    "tools_disabled": matches!(options.tool_choice, Some(genai::chat::ToolChoice::None)),
                    "timeout_seconds": REQUEST_TIMEOUT_SECONDS,
                    "estimate_method": "application_estimate-v1",
                    "serialized_json_estimate": serialized_json_estimate,
                }),
            );
            let result = tokio::select! {
                biased;
                _ = self.cancel.cancelled() => {
                    cost.record_unaccounted_request(estimated_input);
                    emit("request_finished", json!({
                        "request": self.sequence, "outcome": "cancelled",
                        "purpose": purpose, "estimated_input": estimated_input,
                        "estimate_method": "application_estimate-v1",
                        "serialized_json_estimate": serialized_json_estimate,
                        "latency_ms": started.elapsed().as_millis() as u64,
                        "usage": null,
                    }));
                    return Err(TurnError::Cancelled);
                },
                result = tokio::time::timeout(
                    Duration::from_secs(REQUEST_TIMEOUT_SECONDS),
                    self.client.exec_chat(self.target.clone(), request.clone(), Some(options)),
                ) => result,
            };
            if let Ok(Ok(response)) = &result {
                let estimated_output = response
                    .usage
                    .completion_tokens
                    .is_none_or(|tokens| tokens < 0)
                    .then(|| estimate_response_output_tokens(response));
                cost.record_response(&response.usage, estimated_input, estimated_output);
                let stop = match response.stop_reason {
                    Some(StopReason::Completed(_)) => "completed",
                    Some(StopReason::MaxTokens(_)) => "max_tokens",
                    Some(StopReason::ToolCall(_)) => "tool_call",
                    Some(StopReason::ContentFilter(_)) => "content_filter",
                    Some(StopReason::StopSequence(_)) => "stop_sequence",
                    Some(StopReason::Other(_)) => "other",
                    None => "unknown",
                };
                emit(
                    "request_finished",
                    json!({
                        "request": self.sequence, "purpose": purpose, "outcome": "response",
                        "latency_ms": started.elapsed().as_millis() as u64,
                        "estimated_input": estimated_input,
                        "estimate_method": "application_estimate-v1",
                        "serialized_json_estimate": serialized_json_estimate,
                        "estimate_reported_ratio": response.usage.prompt_tokens
                            .filter(|tokens| *tokens > 0)
                            .map(|tokens| estimated_input as f64 / tokens as f64),
                        "usage": RequestUsage::from_genai_usage(&response.usage, purpose),
                        "invalid_usage": response.usage.prompt_tokens.is_some_and(|tokens| tokens < 0)
                            || response.usage.completion_tokens.is_some_and(|tokens| tokens < 0),
                        "stop": stop, "tool_calls": response.tool_calls().len(),
                    }),
                );
            }
            let (retryable, delay, status, timed_out, category, message) = match result {
                Ok(Ok(response)) => return Ok(response),
                Err(_) => (
                    true,
                    Duration::from_secs(1),
                    None,
                    true,
                    "timeout",
                    format!("AI request timed out after {REQUEST_TIMEOUT_SECONDS} seconds."),
                ),
                Ok(Err(error)) => (
                    is_transient(&error),
                    retry_delay(&error),
                    error.status().map(|s| s.as_u16()),
                    transport_error(&error).is_some_and(reqwest::Error::is_timeout),
                    failure_category(&error),
                    format!("AI request failed: {error}"),
                ),
            };
            cost.record_unaccounted_request(estimated_input);
            emit(
                "request_finished",
                json!({
                    "request": self.sequence, "purpose": purpose, "outcome": "error",
                    "estimated_input": estimated_input,
                    "estimate_method": "application_estimate-v1",
                    "serialized_json_estimate": serialized_json_estimate,
                    "latency_ms": started.elapsed().as_millis() as u64,
                    "retryable": retryable, "http_status": status,
                    "timeout": timed_out, "error_category": category, "usage": null,
                }),
            );
            if !retryable || self.retried || delay > Duration::from_secs(30) {
                return Err(TurnError::Failed(message));
            }
            self.retried = true;
            emit(
                "recovery",
                json!({"reason": "transient_request", "delay_ms": delay.as_millis() as u64}),
            );
            tracing::warn!("AI request temporarily failed; retrying once.");
            tokio::select! {
                biased;
                _ = self.cancel.cancelled() => return Err(TurnError::Cancelled),
                _ = tokio::time::sleep(delay) => {}
            }
        }
    }
}

fn failure_category(error: &genai::Error) -> &'static str {
    if let Some(transport) = transport_error(error) {
        if transport.is_timeout() {
            return "timeout";
        }
        if transport.is_connect() {
            return "connection";
        }
        if transport.is_body() || transport.is_decode() {
            return "response_body";
        }
    }
    match error.status().map(|status| status.as_u16()) {
        Some(401 | 403) => "authentication_or_permission",
        Some(429) => "rate_limit",
        Some(408 | 504) => "timeout",
        Some(400..=499) => "http_client",
        Some(500..=599) => "http_server",
        Some(_) => "http_other",
        None => "unknown",
    }
}

fn is_transient(error: &genai::Error) -> bool {
    if error
        .headers()
        .and_then(|headers| headers.get("x-should-retry"))
        .is_some_and(|value| value == "false")
    {
        return false;
    }
    if let Some(status) = error.status() {
        return matches!(status.as_u16(), 408 | 429 | 500 | 502 | 503 | 504 | 529);
    }
    transport_error(error)
        .is_some_and(|error| error.is_timeout() || error.is_connect() || error.is_body())
}

fn transport_error(error: &genai::Error) -> Option<&reqwest::Error> {
    match error {
        genai::Error::WebModelCall { webc_error, .. }
        | genai::Error::WebAdapterCall { webc_error, .. } => match webc_error {
            genai::webc::Error::Reqwest(error) => Some(error),
            _ => None,
        },
        _ => None,
    }
}

fn retry_delay(error: &genai::Error) -> Duration {
    let headers = error.headers();
    if let Some(milliseconds) = headers
        .and_then(|headers| headers.get("retry-after-ms"))
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse::<u64>().ok())
    {
        return Duration::from_millis(milliseconds);
    }
    if let Some(value) = headers
        .and_then(|headers| headers.get(reqwest::header::RETRY_AFTER))
        .and_then(|value| value.to_str().ok())
    {
        if let Ok(seconds) = value.parse::<u64>() {
            return Duration::from_secs(seconds);
        }
        if let Ok(date) = chrono::DateTime::parse_from_rfc2822(value) {
            return (date.with_timezone(&chrono::Utc) - chrono::Utc::now())
                .to_std()
                .unwrap_or(Duration::ZERO);
        }
    }
    Duration::from_secs(1)
}
