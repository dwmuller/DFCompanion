//! Global estimated spending accounting and its installation-local file.

use std::{
    fs,
    io::Write as _,
    path::{Path, PathBuf},
    sync::Mutex,
};

use serde::{Deserialize, Serialize};

use crate::ai_config::ModelPricing;

pub(crate) const BUDGET_FILE_NAME: &str = "dfcompanion-budget.json";
pub(crate) const DEFAULT_SPENDING_LIMIT: f64 = 2.0;
const BUDGET_FILE_VERSION: u32 = 1;

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum BudgetViolation {
    Storage(String),
    LimitReached {
        expenditure: f64,
        limit: f64,
    },
    MissingPricing {
        model_name: String,
        missing: Vec<&'static str>,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum BudgetAssessment {
    Allowed,
    Violation(BudgetViolation),
}

impl BudgetAssessment {
    pub(crate) fn violation(&self) -> Option<&BudgetViolation> {
        match self {
            Self::Allowed => None,
            Self::Violation(violation) => Some(violation),
        }
    }
}

impl BudgetViolation {
    /// Concise reason recorded with an optional Dwarf Fortress pause.
    pub(crate) fn pause_reason(&self) -> String {
        match self {
            Self::Storage(error) => {
                format!("Spending safeguard storage error: {error}")
            }
            Self::LimitReached {
                expenditure,
                limit,
            } => format!(
                "Estimated spending ({}) reached the global spending limit ({}).",
                format_amount(*expenditure),
                format_amount(*limit)
            ),
            Self::MissingPricing { model_name, .. } => format!(
                "Model profile \"{model_name}\" is missing pricing required for the spending safeguard."
            ),
        }
    }

    pub(crate) fn notification_text(&self) -> String {
        match self {
            Self::Storage(error) => format!(
                "AI processing is paused because cumulative spending could not be stored reliably: {error}"
            ),
            Self::LimitReached {
                expenditure,
                limit,
            } => format!(
                "AI processing is paused because estimated spending ({}) reached the global limit ({}).",
                format_amount(*expenditure),
                format_amount(*limit)
            ),
            Self::MissingPricing { model_name, .. } => format!(
                "AI processing is paused because model profile \"{model_name}\" is missing pricing required for budget enforcement."
            ),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct BudgetStatus {
    pub expenditure: f64,
    pub loaded: bool,
    pub error: Option<String>,
}

#[derive(Clone, Debug, Default)]
struct BudgetState {
    path: Option<PathBuf>,
    read_attempted: bool,
    loaded: bool,
    expenditure: f64,
    error: Option<String>,
}

impl BudgetState {
    fn status(&self) -> BudgetStatus {
        BudgetStatus {
            expenditure: self.expenditure,
            loaded: self.loaded,
            error: self.error.clone(),
        }
    }
}

pub(crate) struct BudgetRuntime {
    inner: Mutex<BudgetState>,
    read_only: bool,
}

impl BudgetRuntime {
    pub(crate) fn new(read_only: bool) -> Self {
        Self {
            inner: Mutex::new(BudgetState::default()),
            read_only,
        }
    }

    #[cfg(test)]
    pub(crate) fn set_in_memory_for_test(&self, expenditure: f64) {
        *self.inner.lock().unwrap() = BudgetState {
            path: None,
            read_attempted: true,
            loaded: true,
            expenditure,
            error: None,
        };
    }

    #[cfg(test)]
    pub(crate) fn reset_for_test(&self) {
        *self.inner.lock().unwrap() = BudgetState::default();
    }

    #[cfg(test)]
    pub(crate) fn use_file_for_test(&self, path: PathBuf) -> Result<(), String> {
        *self.inner.lock().unwrap() = BudgetState::default();
        self.initialize(path)
    }

    pub(crate) fn status(&self) -> BudgetStatus {
        self.inner.lock().unwrap().status()
    }

    pub(crate) fn is_ready(&self) -> bool {
        self.inner.lock().unwrap().read_attempted
    }

    /// Records that the DFHack installation path could not be resolved yet.
    /// A later successful resolution clears this error.
    pub(crate) fn set_path_error(&self, error: String) {
        let mut state = self.inner.lock().unwrap();
        if !state.read_attempted {
            state.error = Some(error);
        }
    }

    /// Resolves storage at `path` and loads the persisted expenditure. A missing
    /// file is initialized to zero and written when writable. A corrupt or
    /// unreadable file is retained and reported rather than reset.
    pub(crate) fn initialize(&self, path: PathBuf) -> Result<(), String> {
        let mut state = self.inner.lock().unwrap();
        if state.read_attempted {
            return match &state.error {
                Some(error) => Err(error.clone()),
                None => Ok(()),
            };
        }
        state.path = Some(path.clone());
        state.read_attempted = true;
        match read_expenditure(&path) {
            Ok(Some(expenditure)) => {
                state.expenditure = expenditure;
                state.loaded = true;
                state.error = None;
                Ok(())
            }
            Ok(None) => {
                state.expenditure = 0.0;
                state.loaded = true;
                if self.read_only {
                    state.error = None;
                    Ok(())
                } else {
                    match write_expenditure(&path, 0.0) {
                        Ok(()) => {
                            state.error = None;
                            Ok(())
                        }
                        Err(error) => {
                            let message =
                                format!("Could not initialize {}: {error}", path.display());
                            state.error = Some(message.clone());
                            Err(message)
                        }
                    }
                }
            }
            Err(error) => {
                state.loaded = false;
                let message = format!(
                    "Could not read saved spending from {}: {error}. The file was left unchanged.",
                    path.display()
                );
                state.error = Some(message.clone());
                Err(message)
            }
        }
    }

    /// Replaces the stored expenditure, allowing the player to renew the
    /// budget or repair an unreadable file. Returns an error without changing
    /// the previous value when the write fails.
    pub(crate) fn set_expenditure(&self, expenditure: f64) -> Result<(), String> {
        validate_expenditure(expenditure)?;
        let mut state = self.inner.lock().unwrap();
        if self.read_only {
            return Err("Cumulative spending cannot be changed in read-only mode.".to_owned());
        }
        let Some(path) = state.path.clone() else {
            let message =
                "Saved spending cannot be changed because its file location is unavailable."
                    .to_owned();
            state.error = Some(message.clone());
            return Err(message);
        };
        match write_expenditure(&path, expenditure) {
            Ok(()) => {
                state.expenditure = expenditure;
                state.loaded = true;
                state.read_attempted = true;
                state.error = None;
                Ok(())
            }
            Err(error) => {
                let message = format!(
                    "Could not save spending to {}: {error}. The previous value is unchanged.",
                    path.display()
                );
                state.error = Some(message.clone());
                Err(message)
            }
        }
    }

    /// Adds the estimated cost of a completed turn or compaction. The
    /// in-memory value still advances after a write failure so this process
    /// does not under-report what it spent; enforcement sees the stored error.
    pub(crate) fn record_spend(&self, amount: f64) -> Result<(), String> {
        if !amount.is_finite() || amount < 0.0 {
            return Err("The estimated cost of a turn must be a finite nonnegative number.".into());
        }
        if amount == 0.0 {
            return Ok(());
        }
        let mut state = self.inner.lock().unwrap();
        if !state.loaded {
            let message = state
                .error
                .clone()
                .unwrap_or_else(|| "Saved spending has not been loaded.".to_owned());
            return Err(message);
        }
        let next = state.expenditure + amount;
        if !next.is_finite() {
            let message = "Cumulative estimated spending is too large to represent.".to_owned();
            state.error = Some(message.clone());
            return Err(message);
        }
        if self.read_only {
            state.expenditure = next;
            return Ok(());
        }
        let Some(path) = state.path.clone() else {
            state.expenditure = next;
            let message =
                "Saved spending cannot be written because its file location is unavailable."
                    .to_owned();
            state.error = Some(message.clone());
            return Err(message);
        };
        match write_expenditure(&path, next) {
            Ok(()) => {
                state.expenditure = next;
                state.error = None;
                Ok(())
            }
            Err(error) => {
                state.expenditure = next;
                let message = format!(
                    "Could not save cumulative spending to {}: {error}.",
                    path.display()
                );
                state.error = Some(message.clone());
                Err(message)
            }
        }
    }
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct BudgetFile {
    version: u32,
    expenditure: f64,
}

fn read_expenditure(path: &Path) -> Result<Option<f64>, String> {
    let data = match fs::read(path) {
        Ok(data) => data,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.to_string()),
    };
    let file: BudgetFile =
        serde_json::from_slice(&data).map_err(|error| format!("invalid budget file: {error}"))?;
    if file.version != BUDGET_FILE_VERSION {
        return Err(format!("unsupported budget file version {}", file.version));
    }
    validate_expenditure(file.expenditure)?;
    Ok(Some(file.expenditure))
}

/// Writes through a sibling temporary file so an interrupted write cannot
/// truncate the last good expenditure.
fn write_expenditure(path: &Path, expenditure: f64) -> Result<(), String> {
    validate_expenditure(expenditure)?;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    let data = serde_json::to_vec_pretty(&BudgetFile {
        version: BUDGET_FILE_VERSION,
        expenditure,
    })
    .map_err(|error| error.to_string())?;
    let temporary = path.with_extension("json.tmp");
    let result = (|| {
        let mut file = fs::File::create(&temporary).map_err(|error| error.to_string())?;
        file.write_all(&data).map_err(|error| error.to_string())?;
        file.sync_all().map_err(|error| error.to_string())?;
        drop(file);
        fs::rename(&temporary, path).map_err(|error| error.to_string())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result
}

pub(crate) fn validate_spending_limit(limit: f64) -> Result<(), String> {
    if !limit.is_finite() || limit <= 0.0 {
        return Err("Spending limit must be a positive number.".to_owned());
    }
    Ok(())
}

pub(crate) fn validate_expenditure(expenditure: f64) -> Result<(), String> {
    if !expenditure.is_finite() || expenditure < 0.0 {
        return Err("Estimated expenditure must be a finite nonnegative number.".to_owned());
    }
    Ok(())
}

pub(crate) fn parse_spending_limit(input: &str) -> Result<f64, String> {
    let value = input
        .trim()
        .parse::<f64>()
        .map_err(|_| "Enter a spending limit as a number.".to_owned())?;
    validate_spending_limit(value)?;
    Ok(value)
}

pub(crate) fn parse_expenditure(input: &str) -> Result<f64, String> {
    let value = input
        .trim()
        .parse::<f64>()
        .map_err(|_| "Enter estimated expenditure as a number.".to_owned())?;
    validate_expenditure(value)?;
    Ok(value)
}

/// Formats a budget amount for an editable text field without losing small
/// fractional estimates or adding currency symbols.
pub(crate) fn format_amount(value: f64) -> String {
    if !value.is_finite() {
        return String::new();
    }
    let mut text = format!("{value:.10}");
    while text.contains('.') && text.ends_with('0') {
        text.pop();
    }
    if text.ends_with('.') {
        text.pop();
    }
    if text.is_empty() || text == "-0" {
        "0".to_owned()
    } else {
        text
    }
}

/// Whether the profile's manually configured prices can price every token
/// category. Delegates the decision to the accounting implementation so the
/// accounting's notion of a complete estimate remains authoritative.
pub(crate) fn pricing_is_complete(pricing: ModelPricing) -> bool {
    crate::ai_cost::pricing_is_complete(pricing)
}

/// Names the price fields that prevent complete accounting for this profile.
pub(crate) fn missing_pricing_fields(pricing: ModelPricing) -> Vec<&'static str> {
    let mut missing = Vec::new();
    for (label, value) in [
        ("Input token price", pricing.input_per_million),
        ("Cached input token price", pricing.cached_input_per_million),
        ("Output token price", pricing.output_per_million),
    ] {
        if !matches!(value, Some(value) if value.is_finite() && value >= 0.0) {
            missing.push(label);
        }
    }
    missing
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_path() -> PathBuf {
        std::env::temp_dir().join(format!(
            "dfcompanion-budget-test-{}/{}",
            rand::random::<u64>(),
            BUDGET_FILE_NAME
        ))
    }

    #[test]
    fn should_initialize_a_missing_file_to_zero() {
        let path = temp_path();
        let runtime = BudgetRuntime::new(false);
        runtime.initialize(path.clone()).unwrap();
        assert_eq!(runtime.status().expenditure, 0.0);
        assert_eq!(
            read_expenditure(&path).unwrap(),
            Some(0.0),
            "missing file should be initialized on disk"
        );
        fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    #[test]
    fn should_preserve_expenditure_across_restarts() {
        let path = temp_path();
        let runtime = BudgetRuntime::new(false);
        runtime.initialize(path.clone()).unwrap();
        runtime.record_spend(0.75).unwrap();

        let restarted = BudgetRuntime::new(false);
        restarted.initialize(path.clone()).unwrap();
        assert_eq!(restarted.status().expenditure, 0.75);
        fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    #[test]
    fn should_not_reset_a_corrupt_file() {
        let path = temp_path();
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, "not a budget file").unwrap();
        let runtime = BudgetRuntime::new(false);

        let error = runtime.initialize(path.clone()).unwrap_err();

        assert!(error.contains("left unchanged"));
        assert!(!runtime.status().loaded);
        assert!(runtime.status().error.is_some());
        assert_eq!(fs::read_to_string(&path).unwrap(), "not a budget file");
        fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    #[test]
    fn should_report_a_failed_write_and_keep_the_previous_value() {
        let path = temp_path();
        let runtime = BudgetRuntime::new(false);
        runtime.initialize(path.clone()).unwrap();
        runtime.set_expenditure(1.25).unwrap();
        fs::remove_file(&path).unwrap();
        fs::create_dir(&path).unwrap();

        let error = runtime.set_expenditure(2.5).unwrap_err();

        assert!(error.contains("previous value is unchanged"));
        assert_eq!(runtime.status().expenditure, 1.25);
        assert!(runtime.status().error.is_some());
        fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    #[test]
    fn should_report_a_failed_turn_cost_write() {
        let path = temp_path();
        let runtime = BudgetRuntime::new(false);
        runtime.initialize(path.clone()).unwrap();
        fs::remove_file(&path).unwrap();
        fs::create_dir(&path).unwrap();

        let error = runtime.record_spend(0.5).unwrap_err();

        assert!(error.contains("Could not save cumulative spending"));
        assert_eq!(runtime.status().expenditure, 0.5);
        assert!(runtime.status().error.is_some());
        fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    #[test]
    fn should_persist_a_manual_expenditure_edit() {
        let path = temp_path();
        let runtime = BudgetRuntime::new(false);
        runtime.initialize(path.clone()).unwrap();
        runtime.set_expenditure(4.5).unwrap();

        let restarted = BudgetRuntime::new(false);
        restarted.initialize(path.clone()).unwrap();
        assert_eq!(restarted.status().expenditure, 4.5);
        fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    #[test]
    fn should_reject_invalid_budget_values() {
        assert!(validate_spending_limit(0.0).is_err());
        assert!(validate_spending_limit(-1.0).is_err());
        assert!(validate_spending_limit(f64::NAN).is_err());
        assert!(validate_spending_limit(f64::INFINITY).is_err());
        assert!(validate_expenditure(-0.01).is_err());
        assert!(validate_expenditure(f64::INFINITY).is_err());
    }

    #[test]
    fn should_detect_complete_and_missing_model_pricing_through_accounting() {
        let complete = ModelPricing {
            input_per_million: Some(3.0),
            cached_input_per_million: Some(0.3),
            output_per_million: Some(15.0),
        };
        assert!(pricing_is_complete(complete));
        assert!(missing_pricing_fields(complete).is_empty());

        let partial = ModelPricing {
            input_per_million: Some(3.0),
            cached_input_per_million: None,
            output_per_million: None,
        };
        assert!(!pricing_is_complete(partial));
        assert_eq!(
            missing_pricing_fields(partial),
            vec!["Cached input token price", "Output token price"]
        );
    }
}
