use super::*;
use std::collections::HashSet;

#[derive(Clone, Copy, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub(crate) enum ManagementKind {
    Personas,
    Providers,
    Models,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PersonaDraft {
    pub id: String,
    #[serde(default)]
    pub deleted: bool,
    pub name: String,
    pub persona_text: String,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ProviderDraft {
    pub id: String,
    #[serde(default)]
    pub deleted: bool,
    pub name: String,
    #[serde(default)]
    pub notes: String,
    pub interaction_method: String,
    pub url: String,
    pub discovery_url: String,
    pub discovery_protocol: String,
    #[serde(default)]
    pub confirm_connection_change: bool,
    #[serde(default)]
    pub confirm_external: bool,
    #[serde(default)]
    pub confirm_shared: bool,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ModelDraft {
    pub id: String,
    #[serde(default)]
    pub deleted: bool,
    pub provider_id: String,
    pub name: String,
    pub model_id: String,
    pub context_window_tokens: u32,
    pub max_output_tokens: u32,
    pub reasoning_mode: ReasoningMode,
    #[serde(default)]
    pub input_per_million: Option<f64>,
    #[serde(default)]
    pub cached_input_per_million: Option<f64>,
    #[serde(default)]
    pub output_per_million: Option<f64>,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(tag = "kind", content = "rows", rename_all = "lowercase")]
pub(crate) enum ManagementRows {
    Personas(Vec<PersonaDraft>),
    Providers(Vec<ProviderDraft>),
    Models(Vec<ModelDraft>),
}

impl ManagementRows {
    fn kind(&self) -> ManagementKind {
        match self {
            Self::Personas(_) => ManagementKind::Personas,
            Self::Providers(_) => ManagementKind::Providers,
            Self::Models(_) => ManagementKind::Models,
        }
    }
}

#[derive(Deserialize)]
pub(crate) struct ManagementDraft {
    pub baseline: String,
    #[serde(flatten)]
    pub rows: ManagementRows,
}

pub(crate) struct ManagementSnapshot {
    pub baseline: String,
    pub rows: ManagementRows,
    pub providers: Vec<ProviderSummary>,
}

fn baseline(file: &ConfigurationFile, kind: ManagementKind) -> Result<String, String> {
    match kind {
        ManagementKind::Personas => serde_json::to_string(&file.personas),
        ManagementKind::Providers => serde_json::to_string(&file.providers),
        ManagementKind::Models => serde_json::to_string(&(&file.configurations, &file.providers)),
    }
    .map_err(|_| "Could not prepare management settings.".to_owned())
}

/// Empty IDs create rows; existing IDs must occur exactly once, including staged deletions.
fn validate_ids<'a>(
    existing: impl Iterator<Item = &'a str>,
    submitted: impl Iterator<Item = &'a str>,
) -> Result<(), String> {
    let existing: HashSet<_> = existing.collect();
    let mut seen = HashSet::new();
    for id in submitted.filter(|id| !id.is_empty()) {
        if !existing.contains(id) || !seen.insert(id) {
            return Err("The management list contains an unknown or duplicate row. Choose Revert page before saving.".to_owned());
        }
    }
    if seen != existing {
        return Err(
            "The management list is incomplete. Choose Revert page before saving.".to_owned(),
        );
    }
    Ok(())
}

fn validate_names<'a>(names: impl Iterator<Item = &'a str>, item: &str) -> Result<(), String> {
    let mut seen = HashSet::new();
    for name in names {
        if !seen.insert(name.trim().to_lowercase()) {
            return Err(format!(
                "A {item} named \"{}\" already exists. Use a unique name for each row.",
                name.trim()
            ));
        }
    }
    Ok(())
}

/// Adds or updates one provider and returns its ID. Names are checked by the caller.
fn save_provider_row(next: &mut ConfigurationFile, row: ProviderDraft) -> Result<String, String> {
    validate_provider_notes(&row.notes)?;
    let method = supported_interaction_method_from_name(&row.interaction_method)
        .ok_or("Choose a supported interaction method.")?;
    let protocol = match row.discovery_protocol.as_str() {
        "" => None,
        "OpenAI" => Some(AdapterKind::OpenAI),
        "Anthropic" => Some(AdapterKind::Anthropic),
        _ => return Err("Choose a supported model-list protocol.".to_owned()),
    };
    let id = if row.id.is_empty() {
        let id = new_provider_id(&next.providers)?;
        validate_provider_fields(&row.name, method, &row.url)?;
        next.providers.push(Provider {
            id: id.clone(),
            name: row.name.trim().to_owned(),
            interaction_method: method,
            url: normalize_url(&row.url)?,
            notes: row.notes.trim().to_owned(),
            discovery: None,
        });
        id
    } else {
        row.id
    };
    apply_provider_connection(
        next,
        &id,
        &row.name,
        method,
        &row.url,
        row.confirm_connection_change,
        None,
    )?;
    let unchanged =
        next.providers
            .iter()
            .find(|a| a.id == id)
            .is_some_and(|a| match &a.discovery {
                Some(d) => d.url == row.discovery_url.trim() && Some(d.protocol) == protocol,
                None => row.discovery_url.trim().is_empty() && protocol.is_none(),
            });
    if !unchanged {
        apply_provider_discovery(
            next,
            &id,
            &row.discovery_url,
            protocol,
            row.confirm_external,
            row.confirm_shared,
            None,
        )?;
    }
    Ok(id)
}

impl ConfigurationRepository {
    /// Adds one provider without touching the others, so drafts of them stay valid.
    pub(crate) fn add_provider(&self, draft: ProviderDraft) -> Result<String, String> {
        if !draft.id.is_empty() || draft.deleted {
            return Err("Only a new provider can be added here.".to_owned());
        }
        let mut current = self.write()?;
        ensure_unique_provider_name(&current.providers, &draft.name, None)?;
        let mut next = current.clone();
        let id = save_provider_row(&mut next, draft)?;
        validate_file(&next)?;
        self.persist(&next)?;
        *current = next;
        Ok(id)
    }

    pub(crate) fn management_snapshot(
        &self,
        kind: ManagementKind,
    ) -> Result<ManagementSnapshot, String> {
        let current = self.read()?;
        let mut personas: Vec<_> = current.personas.iter().collect();
        personas.sort_by(|a, b| compare_names(&a.name, &b.name).then_with(|| a.id.cmp(&b.id)));
        let mut providers: Vec<_> = current.providers.iter().collect();
        providers.sort_by(|a, b| compare_names(&a.name, &b.name).then_with(|| a.id.cmp(&b.id)));
        let mut configurations: Vec<_> = current.configurations.iter().collect();
        configurations
            .sort_by(|a, b| compare_names(&a.name, &b.name).then_with(|| a.id.cmp(&b.id)));
        let rows = match kind {
            ManagementKind::Personas => ManagementRows::Personas(
                personas
                    .into_iter()
                    .map(|p| PersonaDraft {
                        id: p.id.clone(),
                        deleted: false,
                        name: p.name.clone(),
                        persona_text: p.persona_text.clone(),
                    })
                    .collect(),
            ),
            ManagementKind::Providers => ManagementRows::Providers(
                providers
                    .iter()
                    .map(|a| ProviderDraft {
                        id: a.id.clone(),
                        deleted: false,
                        name: a.name.clone(),
                        notes: a.notes.clone(),
                        interaction_method: supported_interaction_method_name(a.interaction_method)
                            .unwrap_or_default()
                            .to_owned(),
                        url: a.url.clone(),
                        discovery_url: a
                            .discovery
                            .as_ref()
                            .map(|d| d.url.clone())
                            .unwrap_or_default(),
                        discovery_protocol: a
                            .discovery
                            .as_ref()
                            .and_then(|d| supported_interaction_method_name(d.protocol))
                            .unwrap_or_default()
                            .to_owned(),
                        confirm_connection_change: false,
                        confirm_external: false,
                        confirm_shared: false,
                    })
                    .collect(),
            ),
            ManagementKind::Models => ManagementRows::Models(
                configurations
                    .into_iter()
                    .map(|m| ModelDraft {
                        id: m.id.clone(),
                        deleted: false,
                        provider_id: m.provider_id.clone(),
                        name: m.name.clone(),
                        model_id: m.model_id.clone(),
                        context_window_tokens: m.context_window_tokens,
                        max_output_tokens: m.max_output_tokens,
                        reasoning_mode: m.reasoning_mode,
                        input_per_million: m.pricing.input_per_million,
                        cached_input_per_million: m.pricing.cached_input_per_million,
                        output_per_million: m.pricing.output_per_million,
                    })
                    .collect(),
            ),
        };
        Ok(ManagementSnapshot {
            baseline: baseline(&current, kind)?,
            rows,
            providers: providers
                .into_iter()
                .map(|a| ProviderSummary {
                    id: a.id.clone(),
                    name: a.name.clone(),
                    interaction_method: a.interaction_method,
                    url: a.url.clone(),
                    notes: a.notes.clone(),
                    profile_count: current
                        .configurations
                        .iter()
                        .filter(|m| m.provider_id == a.id)
                        .count(),
                    api_key_saved: false,
                    discovery: a.discovery.clone(),
                })
                .collect(),
        })
    }

    /// Commits one whole management list once; validation or persistence failure changes nothing.
    pub(crate) fn apply_management(
        &self,
        kind: ManagementKind,
        draft: ManagementDraft,
    ) -> Result<(), String> {
        let mut current = self.write()?;
        if draft.rows.kind() != kind || baseline(&current, kind)? != draft.baseline {
            return Err("These settings were changed elsewhere since you started editing, so nothing was saved. Your drafts are still here; choose Revert page to load the saved settings before trying again.".to_owned());
        }
        let mut next = current.clone();
        match draft.rows {
            ManagementRows::Personas(rows) => {
                validate_names(
                    rows.iter().filter(|r| !r.deleted).map(|r| r.name.as_str()),
                    "Persona",
                )?;
                validate_ids(
                    current.personas.iter().map(|p| p.id.as_str()),
                    rows.iter().map(|p| p.id.as_str()),
                )?;
                next.personas.clear();
                for row in rows.into_iter().filter(|r| !r.deleted) {
                    validate_persona(&row.name, &row.persona_text)?;
                    if row.name.trim().eq_ignore_ascii_case("none")
                        && !current
                            .personas
                            .iter()
                            .any(|p| p.id == row.id && p.name.trim().eq_ignore_ascii_case("none"))
                    {
                        return Err(
                            "The name None is reserved for the built-in Persona.".to_owned()
                        );
                    }
                    next.personas.push(Persona {
                        id: if row.id.is_empty() {
                            new_configuration_id()?
                        } else {
                            row.id
                        },
                        name: row.name.trim().to_owned(),
                        persona_text: row.persona_text.trim().to_owned(),
                    });
                }
                if next
                    .active_persona_id
                    .as_ref()
                    .is_some_and(|id| !next.personas.iter().any(|p| &p.id == id))
                {
                    next.active_persona_id = None;
                }
            }
            ManagementRows::Models(rows) => {
                validate_names(
                    rows.iter().filter(|r| !r.deleted).map(|r| r.name.as_str()),
                    "model profile",
                )?;
                validate_ids(
                    current.configurations.iter().map(|m| m.id.as_str()),
                    rows.iter().map(|m| m.id.as_str()),
                )?;
                next.configurations.clear();
                for row in rows.into_iter().filter(|r| !r.deleted) {
                    if current
                        .configurations
                        .iter()
                        .any(|m| m.id == row.id && m.provider_id != row.provider_id)
                    {
                        return Err("An existing profile's provider cannot be changed.".to_owned());
                    }
                    let pricing = ModelPricing {
                        input_per_million: row.input_per_million,
                        cached_input_per_million: row.cached_input_per_million,
                        output_per_million: row.output_per_million,
                    };
                    pricing.validate()?;
                    next.configurations.push(ModelProfile {
                        id: if row.id.is_empty() {
                            new_configuration_id()?
                        } else {
                            row.id
                        },
                        name: row.name.trim().to_owned(),
                        provider_id: row.provider_id,
                        model_id: row.model_id.trim().to_owned(),
                        context_window_tokens: row.context_window_tokens,
                        max_output_tokens: row.max_output_tokens,
                        reasoning_mode: row.reasoning_mode,
                        pricing,
                    });
                }
                if next
                    .active_id
                    .as_ref()
                    .is_some_and(|id| !next.configurations.iter().any(|m| &m.id == id))
                {
                    next.active_id = None;
                }
            }
            ManagementRows::Providers(rows) => {
                validate_names(
                    rows.iter().filter(|r| !r.deleted).map(|r| r.name.as_str()),
                    "provider",
                )?;
                validate_ids(
                    current.providers.iter().map(|a| a.id.as_str()),
                    rows.iter().map(|a| a.id.as_str()),
                )?;
                for row in rows.iter().filter(|r| r.deleted) {
                    if current
                        .configurations
                        .iter()
                        .any(|m| m.provider_id == row.id)
                    {
                        return Err(format!(
                            "Remove all model profiles using {} before deleting it.",
                            row.name
                        ));
                    }
                }
                next.providers
                    .retain(|a| !rows.iter().any(|r| r.id == a.id && r.deleted));
                // Stage all final names first, so valid name swaps aren't order-dependent.
                for provider in &mut next.providers {
                    if let Some(row) = rows.iter().find(|r| r.id == provider.id) {
                        provider.name = row.name.trim().to_owned();
                        provider.notes = row.notes.trim().to_owned();
                    }
                }
                for row in rows.into_iter().filter(|r| !r.deleted) {
                    save_provider_row(&mut next, row)?;
                }
            }
        }
        validate_file(&next)?;
        self.persist(&next)?;
        for provider in &next.providers {
            let renamed = current
                .providers
                .iter()
                .any(|old| old.id == provider.id && old.name != provider.name);
            // Only a label, so a failure must not undo or refuse the save.
            if renamed && self.vault.rename(&provider.id, &provider.name).is_err() {
                tracing::warn!("Could not update a provider's name in the credential vault");
            }
        }
        *current = next;
        Ok(())
    }
}
