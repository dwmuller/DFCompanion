use std::{collections::BTreeMap, fs, path::PathBuf, sync::Mutex};

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Theme {
    #[default]
    Light,
    Dark,
}

impl Theme {
    pub(crate) fn key(self) -> &'static str {
        match self {
            Self::Light => "light",
            Self::Dark => "dark",
        }
    }
}

#[derive(Clone, Deserialize, Serialize)]
struct Settings {
    #[serde(default = "default_chat_autofocus")]
    chat_autofocus: bool,
    #[serde(default)]
    theme: Theme,
    #[serde(flatten)]
    other: BTreeMap<String, serde_json::Value>,
}

fn default_chat_autofocus() -> bool {
    true
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            chat_autofocus: true,
            theme: Theme::Light,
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
        let settings = match fs::read(&path) {
            Ok(data) => serde_json::from_slice(&data)
                .map_err(|error| format!("Could not read settings: {error}"))?,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Settings::default(),
            Err(error) => return Err(format!("Could not read settings: {error}")),
        };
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

    pub(crate) fn theme(&self) -> Result<Theme, String> {
        self.settings
            .lock()
            .map(|settings| settings.theme)
            .map_err(|_| "Settings are unavailable.".to_owned())
    }

    pub(crate) fn set_theme(&self, theme: Theme) -> Result<(), String> {
        self.update(|settings| settings.theme = theme)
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
        settings.set_chat_autofocus(false).unwrap();
        settings.set_theme(Theme::Dark).unwrap();
        let reloaded = SettingsRepository::load(path.clone()).unwrap();
        assert!(!reloaded.chat_autofocus().unwrap());
        assert_eq!(reloaded.theme().unwrap(), Theme::Dark);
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
        fs::remove_file(path).unwrap();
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
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn should_reject_focus_changes_in_read_only_mode() {
        let mut settings = SettingsRepository::in_memory();
        settings.set_read_only();
        assert!(settings.set_chat_autofocus(false).is_err());
        assert!(settings.chat_autofocus().unwrap());
        assert!(settings.set_theme(Theme::Dark).is_err());
        assert_eq!(settings.theme().unwrap(), Theme::Light);
    }
}
