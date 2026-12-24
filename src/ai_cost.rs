//! Estimated monetary cost accounting for AI provider requests.
//!
//! Costs are estimates based on provider-reported token usage and manually
//! configured per-million-token prices. They are never used for enforcement
//! and are not persisted.

use genai::chat::{ChatResponse, Usage};
use tokenx_rs::estimate_token_count;

use crate::ai_config::ModelPricing;

const TOKENS_PER_MILLION: f64 = 1_000_000.0;

/// Token counts in the normalized form used for pricing.
///
/// `input_tokens` is the total reported input, including cached input tokens.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct TokenUsage {
    pub input_tokens: u64,
    pub cached_input_tokens: u64,
    pub output_tokens: u64,
}

impl TokenUsage {
    fn uncached_input_tokens(self) -> u64 {
        self.input_tokens.saturating_sub(self.cached_input_tokens)
    }
}

/// Estimated cost of one completed turn or compaction operation.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct TurnCost {
    /// Sum of costs from requests that could be priced.
    pub amount: f64,
    /// At least one request had all used token categories priced.
    pub priced: bool,
    /// At least one request could not be priced because a rate was missing.
    pub unpriced: bool,
    /// At least one request used estimated or unknown token counts.
    pub incomplete_usage: bool,
}

impl TurnCost {
    /// Whether any provider request was accounted for at all (even zero-token).
    pub fn has_requests(self) -> bool {
        self.priced || self.unpriced || self.incomplete_usage
    }

    #[cfg(test)]
    pub fn incomplete(self) -> bool {
        self.unpriced || self.incomplete_usage
    }
}

/// Process-global running cost summary. Never persisted.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct CostSnapshot {
    pub total: f64,
    pub has_priced_requests: bool,
    pub has_unpriced_requests: bool,
    pub has_incomplete_usage: bool,
    pub last_turn: Option<TurnCost>,
}

/// Accumulates request costs for a single logical turn or compaction.
#[derive(Debug)]
pub(crate) struct TurnCostAccumulator {
    pricing: ModelPricing,
    cost: TurnCost,
}

impl TurnCostAccumulator {
    pub fn new(pricing: ModelPricing) -> Self {
        Self {
            pricing,
            cost: TurnCost::default(),
        }
    }

    /// Records one provider response, preferring its reported usage and
    /// falling back to the application's token estimates only where needed.
    pub fn record_response(
        &mut self,
        usage: &Usage,
        estimated_input_tokens: usize,
        estimated_output_tokens: Option<usize>,
    ) {
        let (tokens, incomplete) =
            normalized_tokens(usage, estimated_input_tokens, estimated_output_tokens);
        self.record_tokens(tokens, incomplete);
    }

    /// Records an attempt that produced no response (error, timeout,
    /// cancellation, or an interrupted connection). Input tokens are estimated
    /// with the application's existing estimate; output tokens are unknown.
    pub fn record_unaccounted_request(&mut self, estimated_input_tokens: usize) {
        self.record_tokens(
            TokenUsage {
                input_tokens: estimated_input_tokens as u64,
                cached_input_tokens: 0,
                output_tokens: 0,
            },
            true,
        );
    }

    fn record_tokens(&mut self, tokens: TokenUsage, incomplete_usage: bool) {
        let uncached = tokens.uncached_input_tokens() as f64;
        let cached = tokens.cached_input_tokens as f64;
        let output = tokens.output_tokens as f64;
        let mut units = 0.0;
        let mut unpriced = false;
        price_category(
            uncached,
            self.pricing.input_per_million,
            &mut units,
            &mut unpriced,
        );
        price_category(
            cached,
            self.pricing.cached_input_per_million,
            &mut units,
            &mut unpriced,
        );
        price_category(
            output,
            self.pricing.output_per_million,
            &mut units,
            &mut unpriced,
        );
        if incomplete_usage {
            self.cost.incomplete_usage = true;
        }
        if unpriced {
            self.cost.unpriced = true;
            return;
        }
        let amount = units / TOKENS_PER_MILLION;
        if amount.is_finite() {
            self.cost.amount += amount;
            self.cost.priced = true;
        } else {
            // An overflow would make the displayed total meaningless; treat
            // the request as unpriced rather than fabricating infinity.
            self.cost.unpriced = true;
        }
    }

    pub fn finish(self) -> TurnCost {
        self.cost
    }
}

fn price_category(tokens: f64, rate: Option<f64>, units: &mut f64, unpriced: &mut bool) {
    if tokens <= 0.0 {
        return;
    }
    match rate {
        Some(rate) if rate.is_finite() && rate >= 0.0 => *units += tokens * rate,
        _ => *unpriced = true,
    }
}

/// Converts genai's normalized usage into priced token categories.
///
/// genai reports `prompt_tokens` as total input including cached input tokens,
/// so cached tokens are subtracted to obtain the uncached input count.
/// Anthropic cache-creation tokens are included in total input but are not
/// reported as cached reads; they are priced at the ordinary input rate.
fn normalized_tokens(
    usage: &Usage,
    estimated_input_tokens: usize,
    estimated_output_tokens: Option<usize>,
) -> (TokenUsage, bool) {
    let mut incomplete = false;
    let input_tokens = match usage.prompt_tokens {
        Some(tokens) if tokens >= 0 => tokens as u64,
        _ => {
            incomplete = true;
            estimated_input_tokens as u64
        }
    };
    let reported_cached = usage
        .prompt_tokens_details
        .as_ref()
        .and_then(|details| details.cached_tokens)
        .filter(|tokens| *tokens >= 0)
        .map_or(0, |tokens| tokens as u64);
    let cached_input_tokens = if reported_cached > input_tokens {
        incomplete = true;
        input_tokens
    } else {
        reported_cached
    };
    let output_tokens = match usage.completion_tokens {
        Some(tokens) if tokens >= 0 => tokens as u64,
        _ => {
            incomplete = true;
            estimated_output_tokens.map_or(0, |tokens| tokens as u64)
        }
    };
    (
        TokenUsage {
            input_tokens,
            cached_input_tokens,
            output_tokens,
        },
        incomplete,
    )
}

/// Estimates output tokens from response content for providers that omit
/// completion usage. Uses the application's existing token estimator.
pub(crate) fn estimate_response_output_tokens(response: &ChatResponse) -> usize {
    let mut tokens = 0usize;
    for text in response.texts() {
        tokens = tokens.saturating_add(estimate_token_count(text));
    }
    if let Some(reasoning) = response.reasoning_content.as_deref() {
        tokens = tokens.saturating_add(estimate_token_count(reasoning));
    }
    for call in response.tool_calls() {
        if let Ok(serialized) = serde_json::to_string(call) {
            tokens = tokens.saturating_add(estimate_token_count(&serialized));
        }
    }
    tokens
}

/// In-memory cumulative cost ledger. The total is global to the DFC process.
#[derive(Debug, Default)]
pub(crate) struct CostLedger {
    snapshot: CostSnapshot,
}

impl CostLedger {
    pub fn record_turn(&mut self, cost: TurnCost) -> CostSnapshot {
        if cost.has_requests() {
            self.record(cost);
            self.snapshot.last_turn = Some(cost);
        }
        self.snapshot
    }

    pub fn record_compaction(&mut self, cost: TurnCost) -> CostSnapshot {
        self.record(cost);
        self.snapshot
    }

    fn record(&mut self, cost: TurnCost) {
        self.snapshot.total += cost.amount;
        self.snapshot.has_priced_requests |= cost.priced;
        self.snapshot.has_unpriced_requests |= cost.unpriced;
        self.snapshot.has_incomplete_usage |= cost.incomplete_usage;
    }

    pub fn snapshot(&self) -> CostSnapshot {
        self.snapshot
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use genai::chat::{CompletionTokensDetails, PromptTokensDetails};

    fn pricing(input: f64, cached: f64, output: f64) -> ModelPricing {
        ModelPricing {
            input_per_million: Some(input),
            cached_input_per_million: Some(cached),
            output_per_million: Some(output),
        }
    }

    fn usage(prompt: i32, cached: Option<i32>, completion: Option<i32>) -> Usage {
        Usage {
            prompt_tokens: Some(prompt),
            prompt_tokens_details: cached.map(|tokens| PromptTokensDetails {
                cached_tokens: Some(tokens),
                ..Default::default()
            }),
            completion_tokens: completion,
            completion_tokens_details: None::<CompletionTokensDetails>,
            total_tokens: None,
        }
    }

    fn assert_close(actual: f64, expected: f64) {
        assert!(
            (actual - expected).abs() < 1e-12,
            "expected {expected}, got {actual}"
        );
    }

    #[test]
    fn should_price_ordinary_input_and_output_tokens() {
        let mut accumulator = TurnCostAccumulator::new(pricing(3.0, 0.3, 15.0));
        accumulator.record_response(&usage(1_000_000, None, Some(500_000)), 0, None);
        let cost = accumulator.finish();
        assert!(cost.priced);
        assert!(!cost.unpriced);
        assert!(!cost.incomplete());
        assert_close(cost.amount, 10.5);
    }

    #[test]
    fn should_price_cached_input_without_double_counting_when_input_includes_cached_tokens() {
        let mut accumulator = TurnCostAccumulator::new(pricing(3.0, 0.3, 15.0));
        // prompt_tokens is the total input (1M), of which 400k were cache reads.
        accumulator.record_response(&usage(1_000_000, Some(400_000), Some(100_000)), 0, None);
        let cost = accumulator.finish();
        assert!(cost.priced);
        assert!(!cost.incomplete());
        // 600k * 3 + 400k * 0.3 + 100k * 15 = 1.8 + 0.12 + 1.5
        assert_close(cost.amount, 3.42);
    }

    #[test]
    fn should_treat_zero_price_as_a_known_zero_cost() {
        let mut accumulator = TurnCostAccumulator::new(pricing(0.0, 0.0, 0.0));
        accumulator.record_response(&usage(500, Some(100), Some(200)), 0, None);
        let cost = accumulator.finish();
        assert_eq!(cost.amount, 0.0);
        assert!(cost.priced);
        assert!(!cost.unpriced);
        assert!(!cost.incomplete_usage);
    }

    #[test]
    fn should_price_zero_tokens_without_requiring_rates() {
        let mut accumulator = TurnCostAccumulator::new(ModelPricing::default());
        accumulator.record_response(&usage(0, None, Some(0)), 0, None);
        let cost = accumulator.finish();
        assert_eq!(cost.amount, 0.0);
        assert!(cost.priced);
        assert!(!cost.unpriced);
        assert!(!cost.incomplete_usage);
    }

    #[test]
    fn should_sum_multiple_provider_requests_in_one_turn() {
        let mut accumulator = TurnCostAccumulator::new(pricing(2.0, 0.5, 4.0));
        accumulator.record_response(&usage(1_000_000, Some(200_000), Some(100_000)), 0, None);
        accumulator.record_response(&usage(500_000, None, Some(50_000)), 0, None);
        let cost = accumulator.finish();
        assert!(cost.priced);
        assert!(!cost.incomplete());
        // First: 800k*2 + 200k*0.5 + 100k*4 = 1.6 + 0.1 + 0.4 = 2.1
        // Second: 500k*2 + 50k*4 = 1.0 + 0.2 = 1.2
        assert_close(cost.amount, 3.3);
    }

    #[test]
    fn should_include_failed_attempt_estimate_and_mark_turn_incomplete() {
        let mut accumulator = TurnCostAccumulator::new(pricing(10.0, 1.0, 20.0));
        accumulator.record_unaccounted_request(100_000);
        accumulator.record_response(&usage(200_000, None, Some(25_000)), 0, None);
        let cost = accumulator.finish();
        assert!(cost.priced);
        assert!(!cost.unpriced);
        assert!(cost.incomplete_usage);
        assert!(cost.incomplete());
        // Failed attempt estimate: 100k*10 = 1.0; success: 200k*10 + 25k*20 = 2.0 + 0.5
        assert_close(cost.amount, 3.5);
    }

    #[test]
    fn should_mark_request_unpriced_when_pricing_is_missing() {
        let mut accumulator = TurnCostAccumulator::new(ModelPricing::default());
        accumulator.record_response(&usage(1_000_000, None, Some(1_000)), 0, None);
        let cost = accumulator.finish();
        assert_eq!(cost.amount, 0.0);
        assert!(!cost.priced);
        assert!(cost.unpriced);
        assert!(cost.incomplete());
    }

    #[test]
    fn should_require_only_rates_for_token_categories_that_were_used() {
        let mut accumulator = TurnCostAccumulator::new(ModelPricing {
            input_per_million: Some(2.0),
            cached_input_per_million: None,
            output_per_million: None,
        });
        accumulator.record_response(&usage(1_000_000, None, Some(0)), 0, None);
        let cost = accumulator.finish();
        assert!(cost.priced);
        assert!(!cost.unpriced);
        assert_close(cost.amount, 2.0);
    }

    #[test]
    fn should_estimate_missing_usage_categories_and_mark_turn_incomplete() {
        let mut accumulator = TurnCostAccumulator::new(pricing(1.0, 0.1, 2.0));
        let partial_usage = Usage {
            prompt_tokens: None,
            prompt_tokens_details: None,
            completion_tokens: None,
            completion_tokens_details: None,
            total_tokens: None,
        };
        accumulator.record_response(&partial_usage, 100_000, Some(50_000));
        let cost = accumulator.finish();
        assert!(cost.priced);
        assert!(cost.incomplete_usage);
        // Input estimate 100k*1 + output estimate 50k*2
        assert_close(cost.amount, 0.2);
    }

    #[test]
    fn should_clamp_inconsistent_cached_tokens_and_mark_usage_incomplete() {
        let mut accumulator = TurnCostAccumulator::new(pricing(1.0, 0.1, 1.0));
        accumulator.record_response(&usage(100, Some(200), Some(0)), 0, None);
        let cost = accumulator.finish();
        assert!(cost.incomplete_usage);
        // Cached is clamped to total input, so all input is priced at cached rate.
        assert_close(cost.amount, 0.00001);
    }

    #[test]
    fn should_accumulate_cumulative_total_across_model_changes() {
        let mut ledger = CostLedger::default();
        let mut first = TurnCostAccumulator::new(pricing(1.0, 0.1, 2.0));
        first.record_response(&usage(1_000_000, None, Some(500_000)), 0, None);
        let snapshot = ledger.record_turn(first.finish());
        assert_close(snapshot.total, 2.0);

        let mut second = TurnCostAccumulator::new(pricing(10.0, 1.0, 20.0));
        second.record_response(&usage(1_000_000, None, Some(500_000)), 0, None);
        let snapshot = ledger.record_turn(second.finish());
        assert_close(snapshot.total, 22.0);
        assert_close(snapshot.last_turn.unwrap().amount, 20.0);
        // Earlier turns are not recalculated when pricing changes.
        assert_close(ledger.snapshot().total, 22.0);
    }

    #[test]
    fn should_preserve_priced_total_while_flagging_unpriced_usage() {
        let mut ledger = CostLedger::default();
        let mut priced = TurnCostAccumulator::new(pricing(1.0, 0.1, 1.0));
        priced.record_response(&usage(1_000_000, None, Some(0)), 0, None);
        ledger.record_turn(priced.finish());

        let mut unpriced = TurnCostAccumulator::new(ModelPricing::default());
        unpriced.record_response(&usage(500_000, None, Some(100)), 0, None);
        let snapshot = ledger.record_turn(unpriced.finish());

        assert_close(snapshot.total, 1.0);
        assert!(snapshot.has_priced_requests);
        assert!(snapshot.has_unpriced_requests);
        assert!(!snapshot.has_incomplete_usage);
        assert_eq!(snapshot.last_turn.unwrap().amount, 0.0);
    }

    #[test]
    fn should_not_replace_last_turn_when_turn_made_no_provider_requests() {
        let mut ledger = CostLedger::default();
        let mut priced = TurnCostAccumulator::new(pricing(1.0, 0.1, 1.0));
        priced.record_response(&usage(1_000, None, Some(0)), 0, None);
        ledger.record_turn(priced.finish());
        let before = ledger.snapshot();

        let snapshot = ledger.record_turn(TurnCost::default());

        assert_eq!(snapshot, before);
        assert_close(snapshot.last_turn.unwrap().amount, 0.001);
    }

    #[test]
    fn should_record_compaction_cost_without_replacing_last_turn() {
        let mut ledger = CostLedger::default();
        let mut turn = TurnCostAccumulator::new(pricing(1.0, 0.1, 1.0));
        turn.record_response(&usage(1_000_000, None, Some(0)), 0, None);
        ledger.record_turn(turn.finish());

        let mut compaction = TurnCostAccumulator::new(pricing(1.0, 0.1, 1.0));
        compaction.record_response(&usage(2_000_000, None, Some(0)), 0, None);
        let snapshot = ledger.record_compaction(compaction.finish());

        assert_close(snapshot.total, 3.0);
        assert_close(snapshot.last_turn.unwrap().amount, 1.0);
    }
}
