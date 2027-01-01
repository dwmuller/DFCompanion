use std::{collections::BTreeMap, fs, path::PathBuf, sync::Mutex};

use serde::{Deserialize, Serialize};

pub(crate) const DEFAULT_CURRENCY_SYMBOL: &str = "$";
const MAX_CURRENCY_SYMBOL_BYTES: usize = 8;

/// Common currency symbols offered in the global currency dropdown.
pub(crate) const CURRENCY_SYMBOL_CHOICES: &[(&str, &str)] = &[
    ("$", "US dollar ($)"),
    ("€", "Euro (€)"),
    ("£", "British pound (£)"),
    ("¥", "Japanese yen (¥)"),
    ("₹", "Indian rupee (₹)"),
    ("₩", "South Korean won (₩)"),
    ("₽", "Russian ruble (₽)"),
    ("R$", "Brazilian real (R$)"),
    ("A$", "Australian dollar (A$)"),
    ("C$", "Canadian dollar (C$)"),
    ("HK$", "Hong Kong dollar (HK$)"),
    ("CHF", "Swiss franc (CHF)"),
    ("kr", "Nordic krone (kr)"),
    ("zł", "Polish złoty (zł)"),
    ("₺", "Turkish lira (₺)"),
];

fn default_currency_symbol() -> String {
    DEFAULT_CURRENCY_SYMBOL.to_owned()
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Theme {
    #[default]
    Light,
    Dark,
    /// Follow the operating system's light/dark preference.
    System,
}

impl Theme {
    pub(crate) fn key(self) -> &'static str {
        match self {
            Self::Light => "light",
            Self::Dark => "dark",
            Self::System => "system",
        }
    }
}

/// Where the Settings window was last left, in physical pixels.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct WindowPlacement {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

#[derive(Clone, Deserialize, Serialize)]
struct Settings {
    #[serde(default = "default_chat_autofocus")]
    chat_autofocus: bool,
    #[serde(default)]
    theme: Theme,
    #[serde(default = "default_currency_symbol")]
    currency_symbol: String,
    /// Existing settings files predate budget enforcement. Defaulting them to
    /// disabled avoids unexpectedly blocking previously working AI use.
    #[serde(default = "default_budget_enforcement_for_existing")]
    budget_enforcement_enabled: bool,
    #[serde(default = "default_spending_limit")]
    spending_limit: f64,
    #[serde(default)]
    pause_game_on_budget_violation: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    settings_window: Option<WindowPlacement>,
    #[serde(flatten)]
    other: BTreeMap<String, serde_json::Value>,
}

fn default_chat_autofocus() -> bool {
    true
}

fn default_budget_enforcement_for_existing() -> bool {
    false
}

fn default_spending_limit() -> f64 {
    crate::budget::DEFAULT_SPENDING_LIMIT
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            chat_autofocus: true,
            theme: Theme::Light,
            currency_symbol: default_currency_symbol(),
            budget_enforcement_enabled: true,
            spending_limit: default_spending_limit(),
            pause_game_on_budget_violation: false,
            settings_window: None,
            other: BTreeMap::new(),
        }
    }
}

pub(crate) struct SettingsRepository {
    path: Option<PathBuf>,
    settings: Mutex<Settings>,
    read_only: bool,
}

impl SettingsRepository {
    pub(crate) fn load_default() -> Result<Self, String> {
        Self::load(
            crate::ai_config::project_dir()
                .config_local_dir()
                .join("settings.json"),
        )
    }

    fn load(path: PathBuf) -> Result<Self, String> {
        let settings: Settings = match fs::read(&path) {
            Ok(data) => serde_json::from_slice(&data)
                .map_err(|error| format!("Could not read settings: {error}"))?,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Settings::default(),
            Err(error) => return Err(format!("Could not read settings: {error}")),
        };
        crate::budget::validate_spending_limit(settings.spending_limit)
            .map_err(|error| format!("Could not read settings: {error}"))?;
        Ok(Self {
            path: Some(path),
            settings: Mutex::new(settings),
            read_only: false,
        })
    }

    #[cfg(test)]
    pub(crate) fn in_memory() -> Self {
        Self {
            path: None,
            settings: Mutex::new(Settings::default()),
            read_only: false,
        }
    }

    pub(crate) fn set_read_only(&mut self) {
        self.read_only = true;
    }

    pub(crate) fn chat_autofocus(&self) -> Result<bool, String> {
        self.settings
            .lock()
            .map(|settings| settings.chat_autofocus)
            .map_err(|_| "Settings are unavailable.".to_owned())
    }

    pub(crate) fn set_chat_autofocus(&self, enabled: bool) -> Result<(), String> {
        self.update(|settings| settings.chat_autofocus = enabled)
    }

    pub(crate) fn settings_window(&self) -> Option<WindowPlacement> {
        self.settings
            .lock()
            .ok()
            .and_then(|settings| settings.settings_window)
    }

    pub(crate) fn set_settings_window(&self, placement: WindowPlacement) -> Result<(), String> {
        self.update(|settings| settings.settings_window = Some(placement))
    }

    pub(crate) fn theme(&self) -> Result<Theme, String> {
        self.settings
            .lock()
            .map(|settings| settings.theme)
            .map_err(|_| "Settings are unavailable.".to_owned())
    }

    pub(crate) fn set_theme(&self, theme: Theme) -> Result<(), String> {
        self.update(|settings| settings.theme = theme)
    }

    pub(crate) fn currency_symbol(&self) -> Result<String, String> {
        self.settings
            .lock()
            .map(|settings| settings.currency_symbol.clone())
            .map_err(|_| "Settings are unavailable.".to_owned())
    }

    pub(crate) fn set_currency_symbol(&self, symbol: &str) -> Result<(), String> {
        let symbol = normalize_currency_symbol(symbol)?;
        self.update(|settings| settings.currency_symbol = symbol)
    }

    pub(crate) fn budget_enforcement_enabled(&self) -> Result<bool, String> {
        self.settings
            .lock()
            .map(|settings| settings.budget_enforcement_enabled)
            .map_err(|_| "Settings are unavailable.".to_owned())
    }

    pub(crate) fn set_budget_enforcement_enabled(&self, enabled: bool) -> Result<(), String> {
        self.update(|settings| settings.budget_enforcement_enabled = enabled)
    }

    pub(crate) fn spending_limit(&self) -> Result<f64, String> {
        self.settings
            .lock()
            .map(|settings| settings.spending_limit)
            .map_err(|_| "Settings are unavailable.".to_owned())
    }

    pub(crate) fn set_spending_limit(&self, limit: f64) -> Result<(), String> {
        crate::budget::validate_spending_limit(limit)?;
        self.update(|settings| settings.spending_limit = limit)
    }

    pub(crate) fn pause_game_on_budget_violation(&self) -> Result<bool, String> {
        self.settings
            .lock()
            .map(|settings| settings.pause_game_on_budget_violation)
            .map_err(|_| "Settings are unavailable.".to_owned())
    }

    pub(crate) fn set_pause_game_on_budget_violation(&self, enabled: bool) -> Result<(), String> {
        self.update(|settings| settings.pause_game_on_budget_violation = enabled)
    }

    fn update(&self, change: impl FnOnce(&mut Settings)) -> Result<(), String> {
        if self.read_only {
            return Err("Settings cannot be changed in read-only mode.".to_owned());
        }
        let mut current = self
            .settings
            .lock()
            .map_err(|_| "Settings are unavailable.".to_owned())?;
        let mut next = current.clone();
        change(&mut next);
        if let Some(path) = &self.path {
            let parent = path
                .parent()
                .ok_or("Could not locate the settings directory.")?;
            fs::create_dir_all(parent)
                .map_err(|error| format!("Could not create settings directory: {error}"))?;
            let data = serde_json::to_vec_pretty(&next)
                .map_err(|error| format!("Could not serialize settings: {error}"))?;
            let temporary = path.with_extension("json.tmp");
            fs::write(&temporary, data)
                .map_err(|error| format!("Could not save settings: {error}"))?;
            fs::rename(&temporary, path)
                .map_err(|error| format!("Could not save settings: {error}"))?;
        }
        *current = next;
        Ok(())
    }
}

pub(crate) fn normalize_currency_symbol(symbol: &str) -> Result<String, String> {
    let trimmed = symbol.trim();
    if trimmed.is_empty() || trimmed.len() > MAX_CURRENCY_SYMBOL_BYTES {
        return Err(format!(
            "Currency symbol must contain between 1 and {MAX_CURRENCY_SYMBOL_BYTES} bytes."
        ));
    }
    if trimmed
        .chars()
        .any(|ch| ch.is_whitespace() || ch.is_control())
    {
        return Err("Currency symbol cannot contain whitespace or control characters.".to_owned());
    }
    Ok(trimmed.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn should_persist_focus_preference_and_preserve_other_settings() {
        let path = std::env::temp_dir().join(format!(
            "dfcompanion-settings-{}.json",
            rand::random::<u64>()
        ));
        fs::write(&path, r#"{"other_setting":{"value":42}}"#).unwrap();
        let settings = SettingsRepository::load(path.clone()).unwrap();
        assert!(settings.chat_autofocus().unwrap());
        assert_eq!(settings.theme().unwrap(), Theme::Light);
        assert_eq!(settings.currency_symbol().unwrap(), "$");
        settings.set_chat_autofocus(false).unwrap();
        settings.set_theme(Theme::Dark).unwrap();
        settings.set_currency_symbol("€").unwrap();
        let reloaded = SettingsRepository::load(path.clone()).unwrap();
        assert!(!reloaded.chat_autofocus().unwrap());
        assert_eq!(reloaded.theme().unwrap(), Theme::Dark);
        assert_eq!(reloaded.currency_symbol().unwrap(), "€");
        reloaded.set_theme(Theme::Light).unwrap();
        assert_eq!(
            SettingsRepository::load(path.clone())
                .unwrap()
                .theme()
                .unwrap(),
            Theme::Light
        );
        let saved: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert_eq!(saved["other_setting"]["value"], 42);
        assert_eq!(saved["currency_symbol"], "€");
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn should_default_currency_symbol_to_dollar_for_existing_settings_files() {
        let path = std::env::temp_dir().join(format!(
            "dfcompanion-settings-no-currency-{}.json",
            rand::random::<u64>()
        ));
        fs::write(&path, r#"{"theme":"dark"}"#).unwrap();

        let settings = SettingsRepository::load(path.clone()).unwrap();

        assert_eq!(settings.currency_symbol().unwrap(), DEFAULT_CURRENCY_SYMBOL);
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn should_reject_empty_or_whitespace_currency_symbols() {
        let settings = SettingsRepository::in_memory();
        assert!(settings.set_currency_symbol("").is_err());
        assert!(settings.set_currency_symbol("   ").is_err());
        assert!(settings.set_currency_symbol("US $").is_err());
        assert_eq!(settings.currency_symbol().unwrap(), "$");
    }

    #[test]
    fn should_not_change_preference_when_save_fails() {
        let path = std::env::temp_dir().join(format!(
            "dfcompanion-settings-missing-{}",
            rand::random::<u64>()
        ));
        fs::write(&path, "blocker").unwrap();
        let settings = SettingsRepository {
            path: Some(path.join("settings.json")),
            settings: Mutex::new(Settings::default()),
            read_only: false,
        };
        assert!(settings.set_chat_autofocus(false).is_err());
        assert!(settings.chat_autofocus().unwrap());
        assert!(settings.set_theme(Theme::Dark).is_err());
        assert_eq!(settings.theme().unwrap(), Theme::Light);
        assert!(settings.set_currency_symbol("€").is_err());
        assert_eq!(settings.currency_symbol().unwrap(), "$");
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn should_default_new_configurations_to_budget_enforcement_with_a_two_unit_limit() {
        let settings = SettingsRepository::in_memory();
        assert!(settings.budget_enforcement_enabled().unwrap());
        assert_eq!(settings.spending_limit().unwrap(), 2.0);
        assert!(!settings.pause_game_on_budget_violation().unwrap());
    }

    #[test]
    fn should_leave_budget_enforcement_disabled_when_migrating_existing_settings() {
        let path = std::env::temp_dir().join(format!(
            "dfcompanion-settings-no-budget-{}.json",
            rand::random::<u64>()
        ));
        fs::write(&path, r#"{"currency_symbol":"€"}"#).unwrap();

        let settings = SettingsRepository::load(path.clone()).unwrap();

        assert!(!settings.budget_enforcement_enabled().unwrap());
        assert_eq!(settings.spending_limit().unwrap(), 2.0);
        assert!(!settings.pause_game_on_budget_violation().unwrap());
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn should_persist_the_optional_game_pause_for_budget_violations() {
        let path = std::env::temp_dir().join(format!(
            "dfcompanion-settings-pause-budget-{}.json",
            rand::random::<u64>()
        ));
        let settings = SettingsRepository::load(path.clone()).unwrap();
        assert!(!settings.pause_game_on_budget_violation().unwrap());
        settings.set_pause_game_on_budget_violation(true).unwrap();
        assert!(SettingsRepository::load(path.clone())
            .unwrap()
            .pause_game_on_budget_violation()
            .unwrap());
        settings.set_pause_game_on_budget_violation(false).unwrap();
        assert!(!SettingsRepository::load(path.clone())
            .unwrap()
            .pause_game_on_budget_violation()
            .unwrap());
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn should_persist_enabling_and_disabling_budget_enforcement() {
        let path = std::env::temp_dir().join(format!(
            "dfcompanion-settings-budget-{}.json",
            rand::random::<u64>()
        ));
        let settings = SettingsRepository::load(path.clone()).unwrap();
        settings.set_budget_enforcement_enabled(false).unwrap();
        settings.set_spending_limit(7.5).unwrap();
        let reloaded = SettingsRepository::load(path.clone()).unwrap();
        assert!(!reloaded.budget_enforcement_enabled().unwrap());
        assert_eq!(reloaded.spending_limit().unwrap(), 7.5);
        reloaded.set_budget_enforcement_enabled(true).unwrap();
        assert!(SettingsRepository::load(path.clone())
            .unwrap()
            .budget_enforcement_enabled()
            .unwrap());
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn should_reject_invalid_spending_limits_without_changing_the_saved_value() {
        let settings = SettingsRepository::in_memory();
        settings.set_spending_limit(3.5).unwrap();
        for invalid in [0.0, -1.0, f64::NAN, f64::INFINITY] {
            assert!(settings.set_spending_limit(invalid).is_err(), "{invalid}");
        }
        assert_eq!(settings.spending_limit().unwrap(), 3.5);
    }

    #[test]
    fn should_reject_focus_changes_in_read_only_mode() {
        let mut settings = SettingsRepository::in_memory();
        settings.set_read_only();
        assert!(settings.set_chat_autofocus(false).is_err());
        assert!(settings.chat_autofocus().unwrap());
        assert!(settings.set_theme(Theme::Dark).is_err());
        assert_eq!(settings.theme().unwrap(), Theme::Light);
        assert!(settings.set_currency_symbol("€").is_err());
        assert_eq!(settings.currency_symbol().unwrap(), "$");
    }
}
