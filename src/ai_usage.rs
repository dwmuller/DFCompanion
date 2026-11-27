use crate::ai_tools::definitions;
use genai::chat::Usage;
use tokenx_rs::estimate_token_count;

#[derive(Clone, Copy, Debug, Default)]
pub struct AiPromptTokenEstimates {
    pub system_text_tokens: usize,
    pub content_tokens: usize,
    pub history_tokens: usize,
    pub notes_tokens: usize,
    pub tools_tokens: usize,
    pub total_tokens: usize,
}

pub fn tools_tokens_estimate() -> usize {
    definitions()
        .iter()
        .map(|def| {
            def.schema
                .as_ref()
                .map_or(0, |schema| estimate_token_count(&schema.to_string()))
                + def
                    .description
                    .as_ref()
                    .map_or(0, |d| estimate_token_count(d))
        })
        .sum::<usize>()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn should_include_tool_schema_tokens_in_estimate() {
        let description_tokens = definitions()
            .iter()
            .filter_map(|definition| definition.description.as_ref())
            .map(|description| estimate_token_count(description))
            .sum::<usize>();

        assert!(tools_tokens_estimate() > description_tokens);
    }

    #[test]
    fn should_format_usage_when_prompt_token_count_is_zero() {
        let usage = AiTurnUsage {
            prompt_tokens: Some(0),
            cached_prompt_tokens: Some(0),
            ..Default::default()
        };
        assert!(usage.summary().contains("[N/A%]"));
    }

    #[test]
    fn should_format_missing_provider_usage_as_unavailable() {
        let summary = AiTurnUsage::default().summary();
        assert!(summary.contains("n/a input"));
        assert!(summary.contains("n/a output"));
        assert!(summary.contains("n/a total"));
    }
}

#[derive(Clone, Debug, Default)]
pub struct AiTurnUsage {
    pub purpose: String,
    pub prompt_tokens: Option<u64>,
    pub cached_prompt_tokens: Option<u64>,
    pub cache_creation_tokens: Option<u64>,
    pub completion_tokens: Option<u64>,
    pub total_reported: Option<u64>,
}

impl AiTurnUsage {
    pub fn from_genai_usage(usage: &Usage, purpose: &str) -> Self {
        AiTurnUsage {
            prompt_tokens: usage.prompt_tokens.map(|t| t as u64),
            cached_prompt_tokens: usage
                .prompt_tokens_details
                .as_ref()
                .and_then(|d| d.cached_tokens.map(|t| t as u64)),
            cache_creation_tokens: usage
                .prompt_tokens_details
                .as_ref()
                .and_then(|d| d.cache_creation_tokens.map(|t| t as u64)),
            completion_tokens: usage.completion_tokens.map(|t| t as u64),
            total_reported: usage.total_tokens.map(|t| t as u64),
            purpose: purpose.to_string(),
        }
    }

    pub(crate) fn summary(&self) -> String {
        let na = || "n/a".to_string();
        let prompt_tokens = self.prompt_tokens.map_or(na(), |t| t.to_string());
        let cached_tokens = self.cached_prompt_tokens.map_or(na(), |t| t.to_string());
        let pct_cached = if let (Some(cached), Some(total @ 1..)) =
            (self.cached_prompt_tokens, self.prompt_tokens)
        {
            (cached * 100 / total).to_string()
        } else {
            "N/A".to_string()
        };

        format!(
            "Tokens for {}:\n  {:>6} input ({:>6} [{:>2}%] cached, {:>6} cache creation), {:>6} output, {:>7} total",
            self.purpose,
            prompt_tokens,
            cached_tokens,
            pct_cached,
            self.cache_creation_tokens.map_or(na(), |t| t.to_string()),
            self.completion_tokens.map_or(na(), |t| t.to_string()),
            self.total_reported.map_or(na(), |t| t.to_string()),
        )
    }
}
