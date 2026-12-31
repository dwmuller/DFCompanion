//! Connection to Dwarf Fortress through DFHack's RemoteFortressReader.
//!
//! [`GameState`] owns one cached DFHack connection. The version check runs only
//! when a connection is (re)established. Query methods validate their arguments,
//! make synchronous DFHack calls, and shape the data for the AI. The only
//! mutating operation pauses a running fortress when AI processing is blocked.
//! These calls block, so async callers should use [`GameState::run`].
//!
//! The AI should know only what the player knows. Creature information therefore
//! comes from the `rpc.dfcompanion` Lua module (see
//! `lua/scripts_modinstalled/internal/dfcompanion/rpc.dfcompanion.lua`),
//! which lists the creatures the player is aware of, grouped like the game's
//! Creatures screen. Queries fail rather than fall back to the unfiltered unit
//! list when that module is unavailable.

use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};
use dfhack_remote::{BlockRequest, Client, CoreRunCommandRequest, CoreRunLuaRequest};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    io::Read,
    path::PathBuf,
    sync::{Arc, Mutex},
};
use tokio::sync::watch;

use crate::geometry::{
    self, block_bounds, validate_plan_size, Bounds, DEFAULT_PLAN_HEIGHT, DEFAULT_PLAN_WIDTH,
};
use crate::notifications::{DisplayMessage, DisplayMessageKind, Notifier};

const TESTED_DWARF_FORTRESS_VERSION: &str = "53.18";
const TESTED_DFHACK_VERSION: &str = "53.18-r1";
pub const MAX_CREATURE_PAGE_SIZE: usize = 50;
pub const MAX_REPORTS: usize = 50;
pub const MAX_ITEM_PAGE_SIZE: usize = 50;
const MAX_CREATURE_REPLY_BYTES: usize = 12 * 1024;
const LUA_MODULE: &str = "rpc.dfcompanion";
pub const MAX_DETAIL_UNITS: usize = 10;
pub const MAX_CANDIDATES: usize = 25;
const MAX_WORK_DETAIL_OFFSET: usize = 5_000;
const MAX_WORK_ORDER_OFFSET: usize = 5_000;
const MAX_ENCODED_CHAT_BYTES: usize = 2 * 1024 * 1024;
const MAX_GEOMETRY_REPLY_BYTES: usize = 24 * 1024;
const MAX_DEITY_OFFSET: usize = 5_000;

/// Filters and independent cursors for deity discovery and a selected deity's roster.
#[derive(Debug, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DeityQuery {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub deity_id: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub deity_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unit_id: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub worshipper_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub min_link_strength: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub min_worshippers: Option<usize>,
    #[serde(default)]
    pub offset: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub limit: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub worshippers_offset: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub worshippers_limit: Option<usize>,
}

impl DeityQuery {
    pub(crate) fn validate(&self) -> Result<(), String> {
        check_list_id(self.deity_id)?;
        if self.unit_id.is_some_and(|id| id < 0)
            || self.min_link_strength.is_some_and(|strength| strength < 0)
        {
            return Err("unit_id and min_link_strength must be non-negative.".to_owned());
        }
        check_page(self.limit.unwrap_or(10))?;
        check_page(self.worshippers_limit.unwrap_or(25))?;
        if self.offset > MAX_DEITY_OFFSET
            || self
                .worshippers_offset
                .is_some_and(|offset| offset > MAX_DEITY_OFFSET)
            || self
                .min_worshippers
                .is_some_and(|count| count > MAX_DEITY_OFFSET)
        {
            return Err("Deity offsets and min_worshippers must not exceed 5000.".to_owned());
        }
        if self.deity_id.is_none()
            && (self.worshippers_offset.is_some() || self.worshippers_limit.is_some())
        {
            return Err("Worshipper paging requires deity_id.".to_owned());
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ListDetail {
    Index,
    #[default]
    Summary,
    Full,
}

impl ListDetail {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Index => "index",
            Self::Summary => "summary",
            Self::Full => "full",
        }
    }
}

fn encode_chat_state(state: &str) -> Result<String, String> {
    if state.len() > crate::ai::MAX_SNAPSHOT_BYTES {
        return Err("Chat history snapshot exceeds the supported size limit.".to_owned());
    }
    let compressed = zstd::stream::encode_all(state.as_bytes(), 0)
        .map_err(|error| format!("Could not compress chat history: {error}"))?;
    let encoded = BASE64.encode(compressed);
    if encoded.len() > MAX_ENCODED_CHAT_BYTES {
        return Err("Encoded chat history exceeds the supported size limit.".to_owned());
    }
    Ok(encoded)
}

/// The separately stored parts of a chat snapshot.
struct SplitChatState {
    game_date: String,
    history: String,
    notes: String,
    knowledge_versions: Option<String>,
    newest_processed_urgent_announcement_id: Option<i64>,
    newest_processed_mundane_announcement_id: Option<i64>,
}

/// Records the real-world UTC time of this save in the snapshot JSON so a later
/// restore can report when the chat state was last written.
fn stamp_chat_save_time(
    state: &str,
    saved_at: chrono::DateTime<chrono::Utc>,
) -> Result<String, String> {
    let mut snapshot: serde_json::Map<String, serde_json::Value> = serde_json::from_str(state)
        .map_err(|error| format!("Chat history snapshot is not a JSON object: {error}"))?;
    snapshot.insert(
        "saved_at".to_owned(),
        serde_json::Value::String(saved_at.to_rfc3339_opts(chrono::SecondsFormat::Secs, true)),
    );
    Ok(serde_json::Value::Object(snapshot).to_string())
}

/// Splits a snapshot into history, notebook, and knowledge versions.
fn split_chat_state(state: &str) -> Result<SplitChatState, String> {
    let mut history: serde_json::Map<String, serde_json::Value> = serde_json::from_str(state)
        .map_err(|error| format!("Chat history snapshot is not a JSON object: {error}"))?;
    let game_date = history
        .get("game_date")
        .and_then(|date| date.as_str())
        .ok_or_else(|| "Chat history snapshot has no game date.".to_owned())?
        .to_owned();
    let mut notes = serde_json::Map::new();
    for key in ["notes", "next_note_id"] {
        if let Some(value) = history.remove(key) {
            notes.insert(key.to_owned(), value);
        }
    }
    let knowledge_versions = history.remove("knowledge_versions").map(|v| v.to_string());
    let newest_processed_urgent_announcement_id = history
        .remove("newest_processed_urgent_announcement_id")
        .and_then(|v| v.as_i64());
    let newest_processed_mundane_announcement_id = history
        .remove("newest_processed_mundane_announcement_id")
        .and_then(|v| v.as_i64());
    Ok(SplitChatState {
        game_date,
        history: serde_json::Value::Object(history).to_string(),
        notes: serde_json::Value::Object(notes).to_string(),
        knowledge_versions,
        newest_processed_urgent_announcement_id,
        newest_processed_mundane_announcement_id,
    })
}

/// Rebuilds a snapshot's JSON from separately stored parts. A missing history
/// restores as empty and a missing notebook as an empty notebook.
fn merge_chat_state(
    game_date: &str,
    history: Option<&str>,
    notes: Option<&str>,
    knowledge_versions: Option<&str>,
    newest_processed_urgent_announcement_id: Option<i64>,
    newest_processed_mundane_announcement_id: Option<i64>,
) -> Result<String, String> {
    let parse =
        |json: &str, what: &str| -> Result<serde_json::Map<String, serde_json::Value>, String> {
            serde_json::from_str(json)
                .map_err(|error| format!("Saved chat {what} is not a JSON object: {error}"))
        };
    let mut merged = match history {
        Some(history) => parse(history, "history")?,
        None => parse(
            &serde_json::json!({
                "version": crate::ai::CHAT_HISTORY_SNAPSHOT_VERSION,
                "game_date": game_date,
                "summary": "",
                "messages": [],
            })
            .to_string(),
            "history",
        )?,
    };
    if merged.contains_key("knowledge_versions") {
        return Err("Saved chat history contains a misplaced knowledge baseline.".to_owned());
    }
    if let Some(notes) = notes {
        for (key, value) in parse(notes, "notes")? {
            if key != "notes" && key != "next_note_id" {
                return Err(format!("Saved chat notes contain an unknown field: {key}"));
            }
            merged.insert(key, value);
        }
    }
    if let Some(versions) = knowledge_versions {
        if versions.len() > crate::ai::MAX_SNAPSHOT_BYTES {
            return Err("Saved knowledge baseline exceeds the supported size limit.".to_owned());
        }
        let value: serde_json::Value = serde_json::from_str(versions)
            .map_err(|error| format!("Saved knowledge baseline is malformed: {error}"))?;
        if !value.is_object() {
            return Err("Saved knowledge baseline is not a JSON object.".to_owned());
        }
        merged.insert("knowledge_versions".to_owned(), value);
    }
    if let Some(id) = newest_processed_urgent_announcement_id {
        merged.insert(
            "newest_processed_urgent_announcement_id".to_owned(),
            serde_json::json!(id),
        );
    }
    if let Some(id) = newest_processed_mundane_announcement_id {
        merged.insert(
            "newest_processed_mundane_announcement_id".to_owned(),
            serde_json::json!(id),
        );
    }
    Ok(serde_json::Value::Object(merged).to_string())
}

/// Decodes the reply of the Lua `load_chat_state`: empty (nothing saved),
/// `json:`/`zstd:` (a whole legacy snapshot), or `split:` followed by a JSON
/// object with `game_date` and optional history, notebook and knowledge versions.
fn decode_chat_state(reply: &str) -> Result<Option<String>, String> {
    if reply.is_empty() {
        return Ok(None);
    }
    if let Some(split) = reply.strip_prefix("split:") {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Parts {
            game_date: String,
            chat_history: Option<String>,
            chat_notes: Option<String>,
            knowledge_versions: Option<String>,
            newest_processed_urgent_announcement_id: Option<i64>,
            newest_processed_mundane_announcement_id: Option<i64>,
        }
        let parts: Parts = serde_json::from_str(split)
            .map_err(|error| format!("Saved chat state is malformed: {error}"))?;
        let decode = |encoded: Option<String>| -> Result<Option<String>, String> {
            encoded
                .map(|encoded| decode_zstd_base64(&encoded))
                .transpose()
        };
        let history = decode(parts.chat_history)?;
        let notes = decode(parts.chat_notes)?;
        if history.is_none()
            && notes.is_none()
            && parts.knowledge_versions.is_none()
            && parts.newest_processed_urgent_announcement_id.is_none()
            && parts.newest_processed_mundane_announcement_id.is_none()
        {
            return Ok(None);
        }
        return merge_chat_state(
            &parts.game_date,
            history.as_deref(),
            notes.as_deref(),
            parts.knowledge_versions.as_deref(),
            parts.newest_processed_urgent_announcement_id,
            parts.newest_processed_mundane_announcement_id,
        )
        .map(Some);
    }
    if let Some(json) = reply.strip_prefix("json:") {
        if json.len() > crate::ai::MAX_SNAPSHOT_BYTES {
            return Err("Saved chat history exceeds the supported size limit.".to_owned());
        }
        return Ok(Some(json.to_owned()));
    }
    let encoded = reply
        .strip_prefix("zstd:")
        .ok_or_else(|| "Saved chat history has an unsupported encoding.".to_owned())?;
    decode_zstd_base64(encoded).map(Some)
}

fn decode_zstd_base64(encoded: &str) -> Result<String, String> {
    if encoded.len() > MAX_ENCODED_CHAT_BYTES {
        return Err("Encoded chat history exceeds the supported size limit.".to_owned());
    }
    let compressed = BASE64
        .decode(encoded)
        .map_err(|error| format!("Could not decode saved chat history: {error}"))?;
    let decoder = zstd::stream::read::Decoder::new(compressed.as_slice())
        .map_err(|error| format!("Could not decompress saved chat history: {error}"))?;
    let mut bytes = Vec::new();
    decoder
        .take((crate::ai::MAX_SNAPSHOT_BYTES + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|error| format!("Could not decompress saved chat history: {error}"))?;
    if bytes.len() > crate::ai::MAX_SNAPSHOT_BYTES {
        return Err("Saved chat history exceeds the supported size limit.".to_owned());
    }
    String::from_utf8(bytes).map_err(|error| format!("Saved chat history is not UTF-8: {error}"))
}

/// Filters for `find_candidates`; all are optional and combined with AND.
#[derive(Debug, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct CandidateQuery {
    pub skill_class: Option<String>,
    pub skill: Option<String>,
    pub skill_key: Option<String>,
    pub min_skill_level: Option<i64>,
    pub coverage_labor: Option<String>,
    pub coverage_skill_key: Option<String>,
    pub coverage_min_skill_level: Option<i64>,
    pub unassigned_to_squad: Option<bool>,
    pub adults_only: Option<bool>,
    pub healthy: Option<bool>,
    pub min_mood: Option<String>,
    pub profession: Option<String>,
    pub attribute: Option<String>,
    pub min_attribute_value: Option<i64>,
    pub sort_by: Option<String>,
    pub limit: Option<usize>,
}
pub const DETAIL_PARTS: [&str; 7] = [
    "skills",
    "attributes",
    "health",
    "mind",
    "inventory",
    "relations",
    "work",
];
pub const SKILL_CLASSES: [&str; 10] = [
    "normal",
    "medical",
    "personal",
    "social",
    "cultural",
    "military_weapon",
    "military_unarmed",
    "military_attack",
    "military_defense",
    "military_misc",
];

/// The groups of the game's Creatures screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CreatureGroup {
    Residents,
    PetsAndLivestock,
    Other,
    DeadOrMissing,
}

impl CreatureGroup {
    const ALL: [CreatureGroup; 4] = [
        Self::Residents,
        Self::PetsAndLivestock,
        Self::Other,
        Self::DeadOrMissing,
    ];

    fn key(self) -> &'static str {
        match self {
            Self::Residents => "residents",
            Self::PetsAndLivestock => "pets",
            Self::Other => "other",
            Self::DeadOrMissing => "dead",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Residents => "residents",
            Self::PetsAndLivestock => "pets_and_livestock",
            Self::Other => "other_creatures",
            Self::DeadOrMissing => "dead_or_missing",
        }
    }
}

/// The creatures the player knows of, as rows produced by the Lua module.
struct KnownCreatures(BTreeMap<&'static str, Vec<Value>>);

impl KnownCreatures {
    fn parse(json_text: &str) -> Result<Self, String> {
        let mut parsed: Value = serde_json::from_str(json_text).map_err(|error| {
            format!("The DFCompanion Lua module returned invalid data: {error}")
        })?;
        let mut groups = BTreeMap::new();
        for group in CreatureGroup::ALL {
            // The Lua JSON encoder writes an empty list as an empty object.
            let rows = match parsed.get_mut(group.key()).map(Value::take) {
                Some(Value::Array(rows)) => rows,
                Some(Value::Object(map)) if map.is_empty() => Vec::new(),
                _ => {
                    return Err(format!(
                        "The DFCompanion Lua module returned no \"{}\" list.",
                        group.key()
                    ))
                }
            };
            groups.insert(group.key(), rows);
        }
        Ok(Self(groups))
    }

    fn rows(&self, group: CreatureGroup) -> &[Value] {
        &self.0[group.key()]
    }

    fn find(&self, id: i64) -> Option<(CreatureGroup, &Value)> {
        CreatureGroup::ALL.into_iter().find_map(|group| {
            self.rows(group)
                .iter()
                .find(|row| row["id"].as_i64() == Some(id))
                .map(|row| (group, row))
        })
    }
}

fn text_field<'a>(row: &'a Value, field: &str) -> &'a str {
    row[field].as_str().unwrap_or("")
}

/// Unnamed creatures (most animals) have an empty name; omit it instead.
fn tidy_row(row: &Value) -> Value {
    let mut row = row.clone();
    if text_field(&row, "name").is_empty() {
        if let Some(object) = row.as_object_mut() {
            object.remove("name");
        }
    }
    row
}

/// The Lua JSON encoder writes an empty list as an empty object; restore the
/// lists that detail parts can leave empty.
fn restore_empty_lists(details: &mut Value) {
    for path in [
        &["skills"][..],
        &["mind", "recent_thoughts"],
        &["mind", "unmet_needs"],
        &["inventory", "items"],
        &["relations", "affiliations"],
        &["relations", "worshipped_deities"],
        &["work", "work_details"],
    ] {
        let mut node = Some(&mut *details);
        for key in path {
            node = node.and_then(|n| n.get_mut(*key));
        }
        if let Some(node) = node {
            if node.as_object().is_some_and(|map| map.is_empty()) {
                *node = json!([]);
            }
        }
    }
    if let Some(work) = details.get_mut("work") {
        restore_empty_list(&mut work["enabled_labors"]);
        restore_empty_list(&mut work["active_automation"]);
        if let Some(enabled_labors) = work["enabled_labors"].as_array_mut() {
            for labor in enabled_labors {
                restore_empty_list(&mut labor["details"]);
            }
        }
    }
    if let Some(work_details) = details
        .get_mut("work")
        .and_then(|work| work.get_mut("work_details"))
        .and_then(Value::as_array_mut)
    {
        for detail in work_details {
            if let Some(labors) = detail.get_mut("labors") {
                restore_empty_list(labors);
            }
        }
    }
}

fn restore_empty_list(value: &mut Value) {
    if value.as_object().is_some_and(|map| map.is_empty()) {
        *value = json!([]);
    }
}

fn restore_work_detail_lists(value: &mut Value) {
    restore_empty_list(&mut value["work_details"]);
    if let Some(work_details) = value["work_details"].as_array_mut() {
        for detail in work_details {
            if let Some(labors) = detail.get_mut("labors") {
                restore_empty_list(labors);
            }
            if let Some(assigned_units) = detail.get_mut("assigned_units") {
                restore_empty_list(assigned_units);
            }
        }
    }
}

fn restore_work_order_lists(value: &mut Value) {
    restore_list_metadata(value);
    restore_empty_list(&mut value["work_orders"]);
    if let Some(work_orders) = value["work_orders"].as_array_mut() {
        for order in work_orders {
            for key in ["item_conditions", "order_conditions"] {
                if let Some(list) = order.get_mut(key) {
                    restore_empty_list(list);
                }
            }
            if let Some(conditions) = order
                .get_mut("item_conditions")
                .and_then(Value::as_array_mut)
            {
                for condition in conditions {
                    if condition.get("contains").is_some() {
                        restore_empty_list(&mut condition["contains"]);
                    }
                }
            }
        }
    }
}

fn restore_reaction_lists(value: &mut Value) {
    restore_empty_list(&mut value["reactions"]);
    if let Some(reactions) = value["reactions"].as_array_mut() {
        for reaction in reactions {
            for key in ["allowed_buildings", "reagents", "products", "flags"] {
                restore_empty_list(&mut reaction[key]);
            }
            if let Some(reagents) = reaction["reagents"].as_array_mut() {
                for reagent in reagents {
                    for key in ["flags", "reagent_flags"] {
                        if reagent.get(key).is_some() {
                            restore_empty_list(&mut reagent[key]);
                        }
                    }
                    if reagent.get("contains").is_some() {
                        restore_empty_list(&mut reagent["contains"]);
                    }
                }
            }
        }
    }
}

fn restore_workshop_lists(value: &mut Value) {
    restore_empty_list(&mut value["workshops"]);
    if let Some(workshops) = value["workshops"].as_array_mut() {
        for workshop in workshops {
            restore_stockpile_links(workshop);
            restore_empty_list(&mut workshop["jobs"]);
            if let Some(jobs) = workshop["jobs"].as_array_mut() {
                for job in jobs {
                    restore_empty_list(&mut job["wait_reasons"]);
                    restore_empty_list(&mut job["flags"]);
                    restore_empty_list(&mut job["requirements"]);
                    if let Some(requirements) = job["requirements"].as_array_mut() {
                        for requirement in requirements {
                            restore_empty_list(&mut requirement["flags"]);
                        }
                    }
                }
            }
        }
    }
}

fn restore_stockpile_links(row: &mut Value) {
    if let Some(links) = row.get_mut("stockpile_links") {
        for key in [
            "give_to_stockpiles",
            "take_from_stockpiles",
            "give_to_workshops",
            "take_from_workshops",
        ] {
            restore_empty_list(&mut links[key]);
        }
    }
}

fn restore_stockpile_lists(value: &mut Value) {
    restore_list_metadata(value);
    restore_empty_list(&mut value["stockpiles"]);
    if let Some(stockpiles) = value["stockpiles"].as_array_mut() {
        for stockpile in stockpiles {
            restore_stockpile_links(stockpile);
        }
    }
}

fn restore_list_metadata(value: &mut Value) {
    if let Some(fields) = value.get_mut("omitted_fields") {
        restore_empty_list(fields);
    }
}

fn restore_production_stock_lists(value: &mut Value) {
    fn restore_requirements(value: &mut Value) {
        if let Some(requirements) = value.as_array_mut() {
            for requirement in requirements {
                restore_empty_list(&mut requirement["flags"]);
                if let Some(stockpiles) = requirement.pointer_mut("/stock/stockpiles") {
                    restore_empty_list(stockpiles);
                }
            }
        }
    }

    if let Some(workshops) = value["workshops"].as_array_mut() {
        for workshop in workshops {
            for key in ["input_stockpiles", "output_stockpiles"] {
                if let Some(stockpiles) = workshop.get_mut(key) {
                    restore_empty_list(stockpiles);
                }
            }
            if let Some(jobs) = workshop["jobs"].as_array_mut() {
                for job in jobs {
                    restore_requirements(&mut job["requirements"]);
                }
            }
        }
    }
    if let Some(orders) = value["work_orders"].as_array_mut() {
        for order in orders {
            if let Some(requirements) = order.get_mut("requirements") {
                restore_requirements(requirements);
            }
        }
    }
}

fn production_block_signals(workshops: &[Value], work_orders: &[Value]) -> Vec<Value> {
    let mut signals = Vec::new();
    for workshop in workshops {
        if let Some(jobs) = workshop["jobs"].as_array() {
            for job in jobs {
                if let Some(reasons) = job["wait_reasons"].as_array() {
                    for reason in reasons.iter().filter_map(Value::as_str) {
                        signals.push(json!({
                            "source": "queued_job",
                            "signal": "wait_reason",
                            "value": reason,
                            "workshop_id": workshop["id"],
                            "job_id": job["id"],
                        }));
                    }
                }
                if job["remaining_dimension"]
                    .as_i64()
                    .is_some_and(|remaining| remaining > 0)
                {
                    signals.push(json!({
                        "source": "queued_job",
                        "signal": "items_not_yet_delivered",
                        "remaining_dimension": job["remaining_dimension"],
                        "workshop_id": workshop["id"],
                        "job_id": job["id"],
                    }));
                }
            }
        }
    }
    for order in work_orders {
        if order["is_active"] == false {
            signals.push(json!({
                "source": "manager_order",
                "signal": "inactive",
                "order_id": order["id"],
            }));
        }
        if order["is_validated"] == false {
            signals.push(json!({
                "source": "manager_order",
                "signal": "not_validated",
                "order_id": order["id"],
            }));
        }
        if let Some(conditions) = order["order_conditions"].as_array() {
            for condition in conditions
                .iter()
                .filter(|condition| condition["satisfied"] == false)
            {
                signals.push(json!({
                    "source": "manager_order",
                    "signal": "unsatisfied_order_condition",
                    "order_id": order["id"],
                    "condition": condition["condition"],
                }));
            }
        }
    }
    signals
}

pub(crate) fn validate_production_selector(
    search: Option<&str>,
    workshop_id: Option<i64>,
    order_id: Option<i64>,
) -> Result<(), String> {
    if search.is_none_or(|search| search.trim().is_empty())
        && workshop_id.is_none()
        && order_id.is_none()
    {
        return Err("Provide search, workshop_id, or order_id.".to_owned());
    }
    if workshop_id.is_some_and(|id| id < 0) || order_id.is_some_and(|id| id < 0) {
        return Err("workshop_id and order_id must be non-negative.".to_owned());
    }
    Ok(())
}

fn validate_detail_parts(include: &[String]) -> Result<(), String> {
    if let Some(part) = include.iter().find(|p| !DETAIL_PARTS.contains(&p.as_str())) {
        return Err(format!(
            "Unknown part \"{part}\"; use any of: {}.",
            DETAIL_PARTS.join(", ")
        ));
    }
    Ok(())
}

fn count_by_race(rows: &[Value]) -> BTreeMap<String, usize> {
    let mut counts = BTreeMap::new();
    for row in rows {
        *counts
            .entry(text_field(row, "race").to_owned())
            .or_default() += 1;
    }
    counts
}

fn matches_search(row: &Value, search: &str) -> bool {
    ["name", "race", "profession"]
        .iter()
        .any(|field| text_field(row, field).to_lowercase().contains(search))
}

#[derive(Default)]
struct Connection {
    client: Option<Client>,
    last_version_warning: Option<String>,
}

/// How far the game has progressed through loading, ordered from least to most
/// usable. Tracking it lets tools that read fort data stay inert until a
/// fortress is loaded, without pausing the conversation.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum LifecycleState {
    /// DFHack could not be reached, so nothing is known. Also the initial
    /// state before the first check.
    #[default]
    Unreachable,
    /// DFHack is reachable but no world is loaded (for example, the title
    /// screen or world generation).
    Initialized,
    /// A world is loaded but no map (for example, legends mode).
    WorldLoaded,
    /// A fortress map is loaded. The only state in which fort tools are safe.
    MapLoaded,
}

/// In-memory lifecycle cache used by the app, UI, and game-tool safety gates.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LifecycleStatus {
    pub state: LifecycleState,
    /// The last non-empty fortress name observed, kept across an unload so the
    /// UI can still name the fortress the player was in.
    pub fortress_name: Option<String>,
    /// Identity of the last observed fortress activation.
    pub session_id: Option<String>,
    /// Saved Persona override for the currently loaded fortress, if present.
    pub fortress_persona_id: Option<String>,
}

/// In-memory lifecycle data returned by DFHack; not persisted by Rust.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LifecycleSnapshot {
    pub world_loaded: bool,
    pub map_loaded: bool,
    pub fortress_name: String,
    pub session_id: Option<String>,
    #[serde(default)]
    pub fortress_persona_id: Option<String>,
    #[serde(default)]
    pub(crate) checkin: Option<CheckinSettings>,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct CheckinSettings {
    pub interval: Option<u32>,
    pub revision: u32,
    #[serde(default)]
    pub event_turns: bool,
    #[serde(default)]
    pub event_revision: u32,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PolledCheckin {
    pub interval: Option<u32>,
    pub revision: u32,
    pub next_due: Option<u64>,
    pub pending_tick: Option<u64>,
    pub pending_date: Option<String>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PolledSignals {
    pub ids: Vec<i64>,
    pub last_scanned_id: Option<i64>,
    pub newest_id: Option<i64>,
    pub oldest_id: Option<i64>,
    #[serde(default)]
    pub newest_mundane_id: Option<i64>,
    pub has_more: bool,
    pub retention_gap: bool,
    pub game_tick: u64,
    pub game_date: String,
    pub paused: bool,
    pub checkin: PolledCheckin,
}

impl PolledSignals {
    fn validate(&self, cursor: Option<i64>) -> Result<(), String> {
        if self.ids.len() > 50
            || self.ids.iter().any(|id| *id < 0)
            || self.ids.windows(2).any(|pair| pair[0] >= pair[1])
            || self
                .ids
                .first()
                .is_some_and(|id| cursor.is_some_and(|c| *id <= c))
            || self.last_scanned_id.is_some_and(|id| id < 0)
            || self.newest_id.is_some_and(|id| id < 0)
            || self.oldest_id.is_some_and(|id| id < 0)
            || self.newest_mundane_id.is_some_and(|id| id < 0)
            || self
                .ids
                .last()
                .is_some_and(|id| self.last_scanned_id.is_none_or(|last| *id > last))
            || self
                .last_scanned_id
                .is_some_and(|last| cursor.is_some_and(|c| last <= c))
            || self.has_more && self.last_scanned_id.is_none()
            || self.checkin.interval.is_some() != self.checkin.next_due.is_some()
            || self.checkin.interval == Some(0)
            || self.checkin.pending_tick.is_some() != self.checkin.pending_date.is_some()
            || self.checkin.pending_tick.is_some() && self.checkin.interval.is_none()
            || validate_game_date(&self.game_date).is_err()
            || self
                .checkin
                .pending_date
                .as_ref()
                .is_some_and(|date| validate_game_date(date).is_err())
        {
            return Err("Invalid game signals returned by DFHack.".into());
        }
        Ok(())
    }
}

impl LifecycleSnapshot {
    pub(crate) fn validate(&self) -> Result<(), String> {
        let valid_session = self.session_id.as_ref().is_some_and(|session| {
            !session.is_empty()
                && session.len() <= 64
                && session
                    .bytes()
                    .all(|byte| byte.is_ascii_hexdigit() || byte == b'-')
        });
        if self.map_loaded {
            if !self.world_loaded || !valid_session {
                return Err("Loaded fortress lifecycle is missing a valid session.".into());
            }
            if self.fortress_persona_id.as_ref().is_some_and(|id| {
                id.is_empty() || id.len() > 128 || id.chars().any(char::is_control)
            }) {
                return Err("Loaded fortress lifecycle contains an invalid Persona ID.".into());
            }
            if self.checkin.as_ref().is_some_and(|settings| {
                settings.revision > i32::MAX as u32
                    || settings.event_revision > i32::MAX as u32
                    || settings
                        .interval
                        .is_some_and(|interval| interval == 0 || interval > i32::MAX as u32)
            }) {
                return Err("Loaded fortress lifecycle contains invalid check-in settings.".into());
            }
        } else if self.session_id.is_some() {
            return Err("Unloaded fortress lifecycle contains a session.".into());
        } else if self.fortress_persona_id.is_some() {
            return Err("Unloaded fortress lifecycle contains a Persona ID.".into());
        } else if self.checkin.is_some() {
            return Err("Unloaded fortress lifecycle contains check-in settings.".into());
        }
        Ok(())
    }
}

/// Cheaply cloneable handle to the shared DFHack connection.
#[derive(Clone)]
pub struct GameState {
    connection: Arc<Mutex<Connection>>,
    notifier: Notifier,
    lifecycle: watch::Receiver<LifecycleStatus>,
    read_only: bool,
}

impl GameState {
    pub(crate) fn save_fortress_settings(
        &self,
        session_id: &str,
        persona_id: &str,
        event_turns: bool,
        periodic_turns: bool,
    ) -> Result<CheckinSettings, String> {
        self.require_writable()?;
        if persona_id.len() > 128 || persona_id.chars().any(char::is_control) {
            return Err("Invalid fortress Persona ID.".to_owned());
        }
        let reply = self
            .with_client("Could not save fortress settings", |client| {
                client.core().run_lua(CoreRunLuaRequest {
                    module: LUA_MODULE.to_owned(),
                    function: "save_settings".to_owned(),
                    arguments: vec![
                        session_id.to_owned(),
                        persona_id.to_owned(),
                        event_turns.to_string(),
                        periodic_turns.to_string(),
                    ],
                })
            })?
            .reply
            .value
            .concat();
        let settings: CheckinSettings = serde_json::from_str(&reply)
            .map_err(|error| format!("Could not parse check-in settings: {error}"))?;
        if settings.event_turns != event_turns
            || settings.interval.is_some() != periodic_turns
            || settings
                .interval
                .is_some_and(|interval| interval == 0 || interval > i32::MAX as u32)
            || settings.revision > i32::MAX as u32
            || settings.event_revision > i32::MAX as u32
        {
            return Err("The game returned invalid fortress settings.".to_owned());
        }
        Ok(settings)
    }

    pub(crate) fn set_checkin_event_turns(
        &self,
        session_id: &str,
        enabled: bool,
    ) -> Result<CheckinSettings, String> {
        self.require_writable()?;
        let reply = self
            .with_client("Could not save urgent announcement setting", |client| {
                client.core().run_lua(CoreRunLuaRequest {
                    module: LUA_MODULE.to_owned(),
                    function: "set_checkin_event_turns".to_owned(),
                    arguments: vec![session_id.to_owned(), enabled.to_string()],
                })
            })?
            .reply
            .value
            .concat();
        let settings: CheckinSettings = serde_json::from_str(&reply)
            .map_err(|error| format!("Could not parse check-in settings: {error}"))?;
        if settings.event_turns != enabled
            || settings.revision > i32::MAX as u32
            || settings.event_revision > i32::MAX as u32
        {
            return Err("The game returned invalid check-in settings.".to_owned());
        }
        Ok(settings)
    }

    pub(crate) fn set_checkin_interval(
        &self,
        session_id: &str,
        interval: Option<u32>,
    ) -> Result<CheckinSettings, String> {
        self.require_writable()?;
        let reply = self
            .with_client("Could not save check-in settings", |client| {
                client.core().run_lua(CoreRunLuaRequest {
                    module: LUA_MODULE.to_owned(),
                    function: "set_checkin_interval".to_owned(),
                    arguments: vec![
                        session_id.to_owned(),
                        interval.map(|value| value.to_string()).unwrap_or_default(),
                    ],
                })
            })?
            .reply
            .value
            .concat();
        let settings: CheckinSettings = serde_json::from_str(&reply)
            .map_err(|error| format!("Could not parse check-in settings: {error}"))?;
        if settings.interval != interval
            || settings.revision > i32::MAX as u32
            || settings.event_revision > i32::MAX as u32
        {
            return Err("The game returned invalid check-in settings.".to_owned());
        }
        Ok(settings)
    }

    pub fn new(notifier: Notifier, lifecycle: watch::Receiver<LifecycleStatus>) -> Self {
        Self::new_with_mode(notifier, lifecycle, false)
    }

    pub(crate) fn new_with_mode(
        notifier: Notifier,
        lifecycle: watch::Receiver<LifecycleStatus>,
        read_only: bool,
    ) -> Self {
        Self {
            connection: Arc::default(),
            notifier,
            lifecycle,
            read_only,
        }
    }

    fn require_writable(&self) -> Result<(), String> {
        if self.read_only {
            Err("Fortress changes are disabled in read-only mode.".to_owned())
        } else {
            Ok(())
        }
    }

    /// Whether a fortress map is loaded, so tools that read fort data are safe
    /// to run. Reads a cached value; it makes no DFHack call of its own.
    pub fn map_loaded(&self) -> bool {
        self.lifecycle.borrow().state >= LifecycleState::MapLoaded
    }

    /// Asks DFHack how far it has loaded. Safe to call at any screen, including
    /// before a world exists: it reads only the loaded/not-loaded flags and the
    /// current site's name.
    pub fn query_lifecycle(&self) -> Result<LifecycleSnapshot, String> {
        let reply = self
            .with_client("Could not query the game's loading state", |client| {
                client.core().run_lua(CoreRunLuaRequest {
                    module: LUA_MODULE.to_owned(),
                    function: if self.read_only {
                        "lifecycle_state_read_only"
                    } else {
                        "lifecycle_state"
                    }
                    .to_owned(),
                    arguments: Vec::new(),
                })
            })?
            .reply
            .value;
        let snapshot: LifecycleSnapshot = serde_json::from_str(&reply.concat())
            .map_err(|error| format!("Could not parse the game state reply: {error}"))?;
        snapshot.validate()?;
        Ok(snapshot)
    }

    pub(crate) fn poll_signals(
        &self,
        session_id: &str,
        cursor: Option<i64>,
    ) -> Result<PolledSignals, String> {
        let reply = self
            .with_client("Could not poll game signals", |client| {
                client.core().run_lua(CoreRunLuaRequest {
                    module: LUA_MODULE.to_owned(),
                    function: if self.read_only {
                        "poll_signals_read_only"
                    } else {
                        "poll_signals"
                    }
                    .to_owned(),
                    arguments: vec![
                        session_id.to_owned(),
                        cursor.map(|id| id.to_string()).unwrap_or_default(),
                    ],
                })
            })?
            .reply
            .value
            .concat();
        let signals: PolledSignals = serde_json::from_str(&reply)
            .map_err(|error| format!("Could not parse game signals: {error}"))?;
        signals.validate(cursor)?;
        Ok(signals)
    }

    pub(crate) fn advance_checkin(
        &self,
        session_id: &str,
        revision: u32,
        previous_due: u64,
        previous_pending: Option<u64>,
        next_due: u64,
    ) -> Result<(), String> {
        self.require_writable()?;
        let reply = self
            .with_client("Could not advance the check-in deadline", |client| {
                client.core().run_lua(CoreRunLuaRequest {
                    module: LUA_MODULE.to_owned(),
                    function: "advance_checkin".to_owned(),
                    arguments: vec![
                        session_id.to_owned(),
                        revision.to_string(),
                        previous_due.to_string(),
                        previous_pending
                            .map(|tick| tick.to_string())
                            .unwrap_or_default(),
                        next_due.to_string(),
                    ],
                })
            })?
            .reply
            .value
            .concat();
        if reply != "true" {
            return Err("DFHack did not confirm the check-in deadline update.".into());
        }
        Ok(())
    }

    /// Loads the raw DFCompanion chat state of the fortress session `session_id`.
    /// Lua fails the call if that session is no longer the loaded one.
    #[tracing::instrument(level = "trace", skip(self), err)]
    pub fn load_chat_state(&self, session_id: &str) -> Result<Option<String>, String> {
        let reply = self
            .with_client("Could not load saved chat history", |client| {
                client.core().run_lua(CoreRunLuaRequest {
                    module: LUA_MODULE.to_owned(),
                    function: "load_chat_state".to_owned(),
                    arguments: vec![session_id.to_owned()],
                })
            })?
            .reply
            .value
            .concat();
        decode_chat_state(&reply)
    }

    /// Updates the fortress Persona atomically with its saved settings.
    /// `None` preserves the selection; an empty ID clears it.
    pub(crate) fn save_settings(
        &self,
        session_id: &str,
        persona_id: Option<&str>,
    ) -> Result<(), String> {
        self.require_writable()?;
        if persona_id.is_some_and(|id| id.len() > 128 || id.chars().any(char::is_control)) {
            return Err("Invalid fortress Persona ID.".to_owned());
        }
        let result = self
            .with_client("Could not save fortress settings", |client| {
                client.core().run_lua(CoreRunLuaRequest {
                    module: LUA_MODULE.to_owned(),
                    function: "save_settings".to_owned(),
                    arguments: std::iter::once(session_id.to_owned())
                        .chain(persona_id.map(str::to_owned))
                        .collect(),
                })
            })?
            .reply
            .value
            .concat();
        parse_lua_boolean_result(&result, "save_settings").and_then(|saved| {
            saved
                .then_some(())
                .ok_or_else(|| "DFHack reported that fortress settings were not saved.".to_owned())
        })
    }

    /// Replaces the raw DFCompanion chat state of the fortress session
    /// `session_id`.
    ///
    /// The Lua side checks the session again immediately before writing so a
    /// delayed request cannot save one fortress activation's state into
    /// another, even for the same site.
    #[tracing::instrument(
        level = "trace",
        skip(self, state),
        fields(session_id, state_bytes = state.len()),
        err
    )]
    pub fn save_chat_state(&self, session_id: &str, state: &str) -> Result<(), String> {
        self.require_writable()?;
        if state.len() > crate::ai::MAX_SNAPSHOT_BYTES {
            return Err("Chat history snapshot exceeds the supported size limit.".to_owned());
        }

        let stamped = stamp_chat_save_time(state, chrono::Utc::now())?;
        if stamped.len() > crate::ai::MAX_SNAPSHOT_BYTES {
            return Err("Chat history snapshot exceeds the supported size limit.".to_owned());
        }
        let split = split_chat_state(&stamped)?;
        let history = encode_chat_state(&split.history)?;
        let notes = encode_chat_state(&split.notes)?;
        let result = self
            .with_client("Could not save chat history", |client| {
                client.core().run_lua(CoreRunLuaRequest {
                    module: LUA_MODULE.to_owned(),
                    function: "save_chat_state".to_owned(),
                    arguments: vec![
                        session_id.to_owned(),
                        split.game_date.clone(),
                        history.clone(),
                        notes.clone(),
                        split.knowledge_versions.clone().unwrap_or_default(),
                        split
                            .newest_processed_urgent_announcement_id
                            .map(|id| id.to_string())
                            .unwrap_or_default(),
                        split
                            .newest_processed_mundane_announcement_id
                            .map(|id| id.to_string())
                            .unwrap_or_default(),
                    ],
                })
            })?
            .reply
            .value
            .concat();
        parse_lua_boolean_result(&result, "save_chat_state").and_then(|saved| {
            saved
                .then_some(())
                .ok_or_else(|| "DFHack reported that chat history was not saved.".to_owned())
        })
    }

    /// Prepends the cached fortress session to the arguments of a
    /// session-guarded Lua function. Without a loaded fortress it sends an
    /// empty session, which Lua rejects, so a stale view of the game fails the
    /// call instead of reading another activation's data.
    fn with_session(&self, arguments: Vec<String>) -> Vec<String> {
        let lifecycle = self.lifecycle.borrow();
        let session = lifecycle
            .session_id
            .clone()
            .filter(|_| lifecycle.state == LifecycleState::MapLoaded)
            .unwrap_or_default();
        std::iter::once(session).chain(arguments).collect()
    }

    /// Runs a blocking query on the blocking thread pool.
    pub async fn run<T, F>(&self, query: F) -> Result<T, String>
    where
        T: Send + 'static,
        F: FnOnce(&GameState) -> Result<T, String> + Send + 'static,
    {
        let game_state = self.clone();
        tokio::task::spawn_blocking(move || query(&game_state))
            .await
            .map_err(|error| format!("DFHack query task failed: {error}"))?
    }

    /// Runs `call` with the cached client, connecting (and checking versions)
    /// first when needed. A call that fails because the link is broken discards
    /// the connection. If that connection was an older one, the call is retried
    /// once on a fresh connection, since the game may have been restarted.
    fn with_client<T>(
        &self,
        what: &str,
        mut call: impl FnMut(&mut Client) -> dfhack_remote::Result<T>,
    ) -> Result<T, String> {
        let mut connection = self
            .connection
            .lock()
            .map_err(|error| format!("DFHack connection state is unavailable: {error}"))?;
        let mut may_retry = connection.client.is_some();
        loop {
            if connection.client.is_none() {
                self.establish(&mut connection)?;
            }
            let client = connection
                .client
                .as_mut()
                .expect("connection was just established");
            match call(client) {
                Ok(value) => return Ok(value),
                Err(error) if is_link_failure(&error) => {
                    connection.client = None;
                    if !may_retry {
                        return Err(format!("{what}: {error}"));
                    }
                    may_retry = false;
                }
                Err(error) => return Err(format!("{what}: {error}")),
            }
        }
    }

    /// Runs a Lua snippet through DFHack's core console interface and returns
    /// everything the snippet printed.
    ///
    /// Unlike [`GameState::run_lua`], this does not go through the DFCompanion
    /// Lua module, so it works before that module is installed and while it is
    /// out of date. That is exactly what the installer needs for its discovery
    /// and bridge probes, which must behave on a stock DFHack. Because the
    /// snippet runs through the console, the answer is whatever it `print`ed;
    /// callers therefore delimit their payload with recognizable markers, and
    /// the fragments are concatenated without added separators so a payload
    /// split across fragments stays contiguous.
    pub(crate) fn run_lua_snippet(&self, what: &str, code: &str) -> Result<String, String> {
        let reply = self.with_client(what, |client| {
            client.core().run_command(CoreRunCommandRequest {
                command: "lua".to_owned(),
                arguments: vec![code.to_owned()],
            })
        })?;
        Ok(reply
            .fragments
            .iter()
            .map(|fragment| fragment.text.as_str())
            .collect())
    }

    /// Checks that DFHack's core remote interface is answering, without using
    /// any DFCompanion Lua script or printing anything to the DFHack console.
    ///
    /// The installation check uses this to notice when DFHack becomes
    /// reachable or goes away while the DFCompanion scripts themselves are
    /// missing or unusable.
    pub(crate) fn core_reachable(&self) -> Result<(), String> {
        self.with_client("Could not reach DFHack", |client| {
            client.remote_fortress_reader().get_version_info()
        })
        .map(|_| ())
    }

    fn establish(&self, connection: &mut Connection) -> Result<(), String> {
        let mut client = dfhack_remote::connect().map_err(|error| {
            format!("Could not connect to the DFHack remote interface: {error}")
        })?;
        let version = client
            .remote_fortress_reader()
            .get_version_info()
            .map_err(|error| format!("Could not check DFHack/game version: {error}"))?
            .reply;
        let warning = version_mismatch_warning(
            version.dwarf_fortress_version.as_deref(),
            version.dfhack_version.as_deref(),
        );
        notify_version_warning(
            warning,
            &mut connection.last_version_warning,
            &self.notifier,
        );
        connection.client = Some(client);
        Ok(())
    }

    fn known_creatures(&self, details: Option<&Value>) -> Result<KnownCreatures, String> {
        let reply = self
            .with_client(
                "Could not determine which creatures the player knows of (is the DFCompanion Lua module installed?)",
                |client| {
                    client.core().run_lua(CoreRunLuaRequest {
                        module: LUA_MODULE.to_owned(),
                        function: "known_creatures".to_owned(),
                        arguments: self.with_session(
                            details.map(|options| vec![options.to_string()]).unwrap_or_default(),
                        ),
                    })
                },
            )?
            .reply
            .value;
        KnownCreatures::parse(&reply.concat())
    }

    /// Returns DFHack's installation configuration directory, where the
    /// installation-global spending file lives.
    pub(crate) fn budget_directory(&self) -> Result<PathBuf, String> {
        let reply = self
            .with_client(
                "Could not locate the Dwarf Fortress installation budget file",
                |client| {
                    client.core().run_lua(CoreRunLuaRequest {
                        module: LUA_MODULE.to_owned(),
                        function: "budget_directory".to_owned(),
                        arguments: Vec::new(),
                    })
                },
            )?
            .reply
            .value
            .concat();
        let path = reply.trim();
        if path.is_empty() {
            return Err("DFHack returned an empty installation data path.".to_owned());
        }
        Ok(PathBuf::from(path))
    }

    pub(crate) fn game_date(&self) -> Result<String, String> {
        let reply = self
            .with_client("Could not retrieve the game date", |client| {
                client.core().run_lua(CoreRunLuaRequest {
                    module: LUA_MODULE.to_owned(),
                    function: "game_date".to_owned(),
                    arguments: Vec::new(),
                })
            })?
            .reply
            .value;
        Ok(reply.concat())
    }

    fn z_offset(&self) -> Result<i64, String> {
        let reply = self
            .with_client("Could not retrieve the display z offset", |client| {
                client.core().run_lua(CoreRunLuaRequest {
                    module: LUA_MODULE.to_owned(),
                    function: "z_offset".to_owned(),
                    arguments: Vec::new(),
                })
            })?
            .reply
            .value;
        reply
            .concat()
            .trim()
            .parse()
            .map_err(|error| format!("Could not parse the display z offset: {error}"))
    }

    /// Pauses a loaded, running fortress and records why so the Lua plugin can
    /// notify the player. Returns false if the fortress was already paused.
    pub fn pause_for_ai_block(&self, reason: &str) -> Result<bool, String> {
        self.require_writable()?;
        let result = self
            .with_client(
                "Could not pause Dwarf Fortress for blocked AI processing",
                |client| {
                    client.core().run_lua(CoreRunLuaRequest {
                        module: LUA_MODULE.to_owned(),
                        function: "pause_for_ai_block".to_owned(),
                        arguments: self.with_session(vec![reason.to_owned()]),
                    })
                },
            )?
            .reply
            .value
            .concat();
        parse_lua_boolean_result(&result, "pause_for_ai_block")
    }

    /// Returns a high-level snapshot: world, pause state, view, and the
    /// number of known creatures in each group.
    ///
    /// Deliberately omits DFHack's save folder name: it is not a stable
    /// fortress identifier (it changes on a new timeline, folder, or
    /// autosave rotation even though the fortress is unchanged) and has
    /// caused the AI to misread an unrelated-to-gameplay change as
    /// significant.
    pub fn fortress_overview(&self) -> Result<Value, String> {
        let map = self
            .with_client("Could not retrieve map info", |client| {
                client.remote_fortress_reader().get_map_info()
            })?
            .reply;
        let paused = self
            .with_client("Could not retrieve pause state", |client| {
                client.remote_fortress_reader().get_pause_state()
            })?
            .reply;
        let view = self
            .with_client("Could not retrieve view info", |client| {
                client.remote_fortress_reader().get_view_info()
            })?
            .reply;
        let creatures = self.known_creatures(None)?;
        let game_date = self.game_date()?;
        let z_offset = self.z_offset()?;
        let counts = CreatureGroup::ALL
            .into_iter()
            .map(|group| (group.label(), creatures.rows(group).len()))
            .collect::<BTreeMap<_, _>>();
        Ok(json!({
            "world_name": map.world_name_english.or(map.world_name),
            "paused": paused,
            "game_date": game_date,
            "map_size_in_blocks": map.block_size_x.zip(map.block_size_y).zip(map.block_size_z)
                .map(|((x, y), z)| json!({"x": x, "y": y, "z": z})),
            "view_position": view.view_pos_x.zip(view.view_pos_y).zip(view.view_pos_z)
                .map(|((x, y), z)| json!({"x": x, "y": y, "z": i64::from(z) + z_offset})),
            "followed_unit_id": view.follow_unit_id.filter(|id| *id >= 0),
            "known_creature_counts": counts,
            "pets_and_livestock_by_race": count_by_race(creatures.rows(CreatureGroup::PetsAndLivestock)),
        }))
    }

    /// Summarizes where the fortress's known places are distributed by UI z
    /// level, without returning a raw tile map.
    pub fn geometry_overview(&self) -> Result<Value, String> {
        let mut result = self.call_lua_json(
            "summarize fortress geometry",
            "geometry_overview",
            Vec::new(),
        )?;
        let map = self
            .with_client("Could not retrieve map dimensions for geometry", |client| {
                client.remote_fortress_reader().get_map_info()
            })?
            .reply;
        let view = self
            .with_client(
                "Could not retrieve the current view for geometry",
                |client| client.remote_fortress_reader().get_view_info(),
            )?
            .reply;
        let z_offset = self.z_offset()?;
        result["map_size_in_tiles"] = map
            .block_size_x
            .zip(map.block_size_y)
            .zip(map.block_size_z)
            .map(|((x, y), z)| json!({"x": x * 16, "y": y * 16, "z": z}))
            .unwrap_or(Value::Null);
        result["view_position"] = view
            .view_pos_x
            .zip(view.view_pos_y)
            .zip(view.view_pos_z)
            .map(|((x, y), z)| json!({"x": x, "y": y, "z": i64::from(z) + z_offset}))
            .unwrap_or(Value::Null);
        result["view_size"] = view
            .view_size_x
            .zip(view.view_size_y)
            .map(|(x, y)| json!({"x": x, "y": y}))
            .unwrap_or(Value::Null);
        if result["levels"]
            .as_object()
            .is_some_and(|levels| levels.is_empty())
        {
            result["levels"] = json!([]);
        }
        Ok(result)
    }

    /// Returns a bounded player-visible ASCII floor plan and nearby places.
    /// Coordinates and z levels in the result use the game's UI coordinate
    /// convention; omitted x/y centers the plan on the current game view.
    pub fn floor_plan(
        &self,
        z: i64,
        x: Option<i32>,
        y: Option<i32>,
        width: Option<i32>,
        height: Option<i32>,
    ) -> Result<Value, String> {
        let width = width.unwrap_or(DEFAULT_PLAN_WIDTH);
        let height = height.unwrap_or(DEFAULT_PLAN_HEIGHT);
        validate_plan_size(width, height)?;

        let map = self
            .with_client("Could not retrieve map dimensions for geometry", |client| {
                client.remote_fortress_reader().get_map_info()
            })?
            .reply;
        let map_width = map
            .block_size_x
            .ok_or_else(|| "DFHack did not report the map width.".to_owned())?
            .checked_mul(16)
            .ok_or_else(|| "The map width is too large.".to_owned())?;
        let map_height = map
            .block_size_y
            .ok_or_else(|| "DFHack did not report the map height.".to_owned())?
            .checked_mul(16)
            .ok_or_else(|| "The map height is too large.".to_owned())?;
        let map_z = map
            .block_size_z
            .ok_or_else(|| "DFHack did not report the map depth.".to_owned())?;
        let view = self
            .with_client(
                "Could not retrieve the current view for geometry",
                |client| client.remote_fortress_reader().get_view_info(),
            )?
            .reply;
        let default_center_x = view
            .view_pos_x
            .zip(view.view_size_x)
            .map(|(position, size)| position + size / 2);
        let default_center_y = view
            .view_pos_y
            .zip(view.view_size_y)
            .map(|(position, size)| position + size / 2);
        let center_x = x.or(default_center_x).ok_or_else(|| {
            "DFHack did not report an x coordinate for the current view.".to_owned()
        })?;
        let center_y = y.or(default_center_y).ok_or_else(|| {
            "DFHack did not report a y coordinate for the current view.".to_owned()
        })?;
        if x.is_some_and(|x| !(0..map_width).contains(&x)) {
            return Err(format!(
                "x must be between 0 and {} for this map.",
                map_width - 1
            ));
        }
        if y.is_some_and(|y| !(0..map_height).contains(&y)) {
            return Err(format!(
                "y must be between 0 and {} for this map.",
                map_height - 1
            ));
        }

        let z_offset = self.z_offset()?;
        let internal_z = z
            .checked_sub(z_offset)
            .ok_or_else(|| "The z coordinate is outside the supported range.".to_owned())?;
        let internal_z = i32::try_from(internal_z)
            .map_err(|_| "The z coordinate is outside the supported range.".to_owned())?;
        if !(0..map_z).contains(&internal_z) {
            return Err(format!(
                "z must be between {z_offset} and {} for this map.",
                i64::from(map_z - 1) + z_offset
            ));
        }

        let requested = Bounds::from_center(center_x, center_y, width, height);
        let bounds = requested.clamp(map_width, map_height);
        let (min_block_x, min_block_y, max_block_x, max_block_y) = block_bounds(bounds);
        let blocks_needed = (max_block_x - min_block_x) * (max_block_y - min_block_y);
        let blocks = self
            .with_client("Could not retrieve fortress map blocks", |client| {
                client
                    .remote_fortress_reader()
                    .get_block_list(BlockRequest {
                        blocks_needed: Some(blocks_needed),
                        min_x: Some(min_block_x),
                        max_x: Some(max_block_x),
                        min_y: Some(min_block_y),
                        max_y: Some(max_block_y),
                        min_z: Some(internal_z),
                        max_z: Some(internal_z + 1),
                        force_reload: Some(true),
                    })
            })?
            .reply;
        let tiletypes = self
            .with_client("Could not retrieve fortress tile types", |client| {
                client.remote_fortress_reader().get_tiletype_list()
            })?
            .reply
            .tiletype_list;
        let mut result = geometry::floor_plan(&blocks, &tiletypes, bounds, z)?;

        let mut places = self.call_lua_json(
            "list places in the geometry area",
            "geometry_places",
            vec![
                bounds.x1.to_string(),
                bounds.y1.to_string(),
                bounds.x2.to_string(),
                bounds.y2.to_string(),
                z.to_string(),
            ],
        )?;
        if places["places"]
            .as_object()
            .is_some_and(|map| map.is_empty())
        {
            places["places"] = json!([]);
        }
        result["places"] = places["places"].take();
        result["more_places"] = places["more_places"].take();
        result["centered_at"] = json!({"x": center_x, "y": center_y});
        result["clipped_to_map"] = json!(bounds != requested);
        let encoded_bytes = result.to_string().len();
        if encoded_bytes > MAX_GEOMETRY_REPLY_BYTES {
            return Err(format!(
                "The floor plan reply exceeded the {MAX_GEOMETRY_REPLY_BYTES}-byte limit. Request a smaller area."
            ));
        }
        Ok(result)
    }

    /// Describes the player-visible terrain and objects at one UI-coordinate
    /// tile. Hidden tiles return only the requested position and a redaction note.
    pub fn inspect_tile(&self, x: i32, y: i32, z: i64) -> Result<Value, String> {
        if x < 0 || y < 0 {
            return Err("x and y must be non-negative map coordinates.".to_owned());
        }
        self.call_lua_json(
            "inspect tile",
            "inspect_tile",
            vec![x.to_string(), y.to_string(), z.to_string()],
        )
    }

    /// Returns information about up to `MAX_DETAIL_UNITS` creatures the player
    /// knows of: everything the lists show plus the requested `include` parts.
    /// Creatures the player does not know of are listed in `not_found`.
    pub fn unit_details(
        &self,
        unit_ids: &[i32],
        include: &[String],
        skill_class: Option<&str>,
        min_skill_level: Option<i64>,
    ) -> Result<Value, String> {
        if !(1..=MAX_DETAIL_UNITS).contains(&unit_ids.len()) {
            return Err(format!("Give between 1 and {MAX_DETAIL_UNITS} unit IDs."));
        }
        validate_detail_parts(include)?;
        if let Some(class) = skill_class {
            if !SKILL_CLASSES.contains(&class) {
                return Err(format!(
                    "Unknown skill class \"{class}\"; use one of: {}.",
                    SKILL_CLASSES.join(", ")
                ));
            }
        }
        let parts = include
            .iter()
            .map(|part| (part.as_str(), true))
            .collect::<BTreeMap<_, _>>();
        let options = json!({
            "ids": unit_ids,
            "parts": parts,
            "skill_class": skill_class,
            "min_skill_level": min_skill_level,
        });
        let creatures = self.known_creatures(Some(&options))?;
        let mut units = Vec::new();
        let mut not_found = Vec::new();
        for &id in unit_ids {
            match creatures.find(i64::from(id)) {
                Some((group, row)) => {
                    let mut details = tidy_row(row);
                    details["group"] = json!(group.label());
                    restore_empty_lists(&mut details);
                    units.push(details);
                }
                None => not_found.push(id),
            }
        }
        if units.is_empty() {
            return Err(format!("No known creature with ID {}.", not_found[0]));
        }
        let mut result = json!({"units": units});
        if !not_found.is_empty() {
            result["not_found"] = json!(not_found);
        }
        Ok(result)
    }

    pub fn next_urgent_announcements(
        &self,
        limit: usize,
        since_id: Option<i64>,
    ) -> Result<Value, String> {
        self.announcement_reports(
            "next_urgent_announcements",
            limit,
            None,
            None,
            None,
            since_id,
            None,
            None,
        )
    }

    pub fn next_mundane_announcements(
        &self,
        limit: usize,
        since_id: Option<i64>,
    ) -> Result<Value, String> {
        self.announcement_reports(
            "next_mundane_announcements",
            limit,
            None,
            None,
            None,
            since_id,
            None,
            None,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn recent_announcements(
        &self,
        limit: usize,
        from: Option<&str>,
        to: Option<&str>,
        category: Option<&str>,
        since_id: Option<i64>,
        until_id: Option<i64>,
        before_id: Option<i64>,
    ) -> Result<Value, String> {
        self.announcement_reports(
            "recent_announcements",
            limit,
            from,
            to,
            category,
            since_id,
            until_id,
            before_id,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn announcement_reports(
        &self,
        kind: &str,
        limit: usize,
        from: Option<&str>,
        to: Option<&str>,
        category: Option<&str>,
        since_id: Option<i64>,
        until_id: Option<i64>,
        before_id: Option<i64>,
    ) -> Result<Value, String> {
        if !(1..=MAX_REPORTS).contains(&limit) {
            return Err(format!(
                "The report limit must be between 1 and {MAX_REPORTS}."
            ));
        }
        for (name, value) in [("from", from), ("to", to)] {
            if let Some(value) = value.filter(|v| !v.is_empty()) {
                validate_game_date(value).map_err(|error| format!("Invalid {name}: {error}"))?;
            }
        }
        for (name, value) in [
            ("since_id", since_id),
            ("until_id", until_id),
            ("before_id", before_id),
        ] {
            if value.is_some_and(|id| id < 0) {
                return Err(format!("{name} must be non-negative."));
            }
        }
        let lua_arguments = match kind {
            "next_urgent_announcements" | "next_mundane_announcements" => vec![
                limit.to_string(),
                since_id.map(|id| id.to_string()).unwrap_or_default(),
            ],
            "recent_announcements" => vec![
                limit.to_string(),
                from.unwrap_or_default().to_owned(),
                to.unwrap_or_default().to_owned(),
                category.unwrap_or_default().to_owned(),
                since_id.map(|id| id.to_string()).unwrap_or_default(),
                until_id.map(|id| id.to_string()).unwrap_or_default(),
                before_id.map(|id| id.to_string()).unwrap_or_default(),
            ],
            _ => return Err(format!("Unknown announcement query: {kind}.")),
        };
        let reply = self
            .with_client(
                "Could not retrieve game announcements (is the DFCompanion Lua module installed?)",
                |client| {
                    client.core().run_lua(CoreRunLuaRequest {
                        module: LUA_MODULE.to_owned(),
                        function: kind.to_owned(),
                        arguments: self.with_session(lua_arguments.clone()),
                    })
                },
            )?
            .reply
            .value;
        serde_json::from_str(&reply.concat())
            .map_err(|error| format!("Could not parse game announcement reply: {error}"))
    }

    /// Returns food and drink stocks with rough days of supply (see
    /// `food_drink_summary` in the Lua module).
    pub fn food_drink_summary(&self) -> Result<Value, String> {
        let reply = self
            .with_client(
                "Could not summarize food and drink (is the DFCompanion Lua module installed?)",
                |client| {
                    client.core().run_lua(CoreRunLuaRequest {
                        module: LUA_MODULE.to_owned(),
                        function: "food_drink_summary".to_owned(),
                        arguments: self.with_session(Vec::new()),
                    })
                },
            )?
            .reply
            .value;
        serde_json::from_str(&reply.concat())
            .map_err(|error| format!("Could not parse the food and drink summary: {error}"))
    }

    /// Calls a Lua function in the DFCompanion module with string arguments and
    /// parses its JSON reply, turning an `error` field into `Err`.
    fn call_lua_json(
        &self,
        what: &str,
        function: &str,
        arguments: Vec<String>,
    ) -> Result<Value, String> {
        let reply = self
            .with_client(
                &format!("Could not {what} (is the DFCompanion Lua module installed?)"),
                |client| {
                    client.core().run_lua(CoreRunLuaRequest {
                        module: LUA_MODULE.to_owned(),
                        function: function.to_owned(),
                        arguments: self.with_session(arguments.clone()),
                    })
                },
            )?
            .reply
            .value;
        let value: Value = serde_json::from_str(&reply.concat())
            .map_err(|error| format!("Could not parse the {what} reply: {error}"))?;
        match value.get("error").and_then(Value::as_str) {
            Some(message) => Err(message.to_owned()),
            None => Ok(value),
        }
    }

    /// Fails unless the cached fortress session is still the one DFHack has
    /// loaded. Used before tools that may not make a session-guarded call.
    pub fn check_session(&self) -> Result<(), String> {
        self.call_lua_json("verify the fortress session", "check_session", Vec::new())
            .map(|_| ())
    }

    /// Residents matching all the filters in `query`, best first (see
    /// `find_candidates` in the Lua module).
    pub fn find_candidates(&self, query: &CandidateQuery) -> Result<Value, String> {
        if let Some(class) = query.skill_class.as_deref() {
            if !SKILL_CLASSES.contains(&class) {
                return Err(format!(
                    "Unknown skill class \"{class}\"; use one of: {}.",
                    SKILL_CLASSES.join(", ")
                ));
            }
        }
        if query
            .limit
            .is_some_and(|limit| !(1..=MAX_CANDIDATES).contains(&limit))
        {
            return Err(format!("limit must be between 1 and {MAX_CANDIDATES}."));
        }
        let mut options = serde_json::to_value(query).map_err(|error| error.to_string())?;
        if let Some(map) = options.as_object_mut() {
            map.retain(|_, value| !value.is_null());
        }
        let mut result = self.call_lua_json(
            "search for candidates",
            "find_candidates",
            vec![options.to_string()],
        )?;
        if result["candidates"]
            .as_object()
            .is_some_and(|map| map.is_empty())
        {
            result["candidates"] = json!([]);
        }
        Ok(result)
    }

    /// Housing summary with one paged list (see `housing` in the Lua module).
    pub fn housing(
        &self,
        list: &str,
        z: Option<i64>,
        offset: usize,
        limit: usize,
    ) -> Result<Value, String> {
        check_page(limit)?;
        self.call_lua_json(
            "describe housing",
            "housing",
            vec![
                list.to_owned(),
                z.map(|z| z.to_string()).unwrap_or_default(),
                offset.to_string(),
                limit.to_string(),
            ],
        )
    }

    /// A page of non-bedroom zones (see `list_zones` in the Lua module).
    pub fn list_zones(
        &self,
        zone_type: Option<&str>,
        offset: usize,
        limit: usize,
        detail: ListDetail,
        id: Option<i32>,
        z: Option<i64>,
    ) -> Result<Value, String> {
        check_page(limit)?;
        check_list_id(id)?;
        let mut result = self.call_lua_json(
            "list zones",
            "list_zones",
            vec![
                zone_type.unwrap_or_default().to_owned(),
                offset.to_string(),
                limit.to_string(),
                detail.as_str().to_owned(),
                id.map(|id| id.to_string()).unwrap_or_default(),
                z.map(|z| z.to_string()).unwrap_or_default(),
            ],
        )?;
        restore_empty_list(&mut result["zones"]);
        restore_list_metadata(&mut result);
        Ok(result)
    }

    /// Squads with members, defined uniforms and what each member carries.
    pub fn list_squads(
        &self,
        name: Option<&str>,
        offset: usize,
        limit: usize,
    ) -> Result<Value, String> {
        check_page(limit)?;
        self.call_lua_json(
            "list squads",
            "list_squads",
            vec![
                name.unwrap_or_default().to_owned(),
                offset.to_string(),
                limit.to_string(),
            ],
        )
    }

    /// Stockpiles with position, accepted categories, fullness and contents.
    pub fn list_stockpiles(
        &self,
        category: Option<&str>,
        name: Option<&str>,
        offset: usize,
        limit: usize,
        detail: ListDetail,
        id: Option<i32>,
    ) -> Result<Value, String> {
        check_page(limit)?;
        check_list_id(id)?;
        let mut result = self.call_lua_json(
            "list stockpiles",
            "list_stockpiles",
            vec![
                category.unwrap_or_default().to_owned(),
                name.unwrap_or_default().to_owned(),
                offset.to_string(),
                limit.to_string(),
                detail.as_str().to_owned(),
                id.map(|id| id.to_string()).unwrap_or_default(),
            ],
        )?;
        restore_stockpile_lists(&mut result);
        Ok(result)
    }

    /// Named locations such as temples and hospitals.
    pub fn list_locations(&self) -> Result<Value, String> {
        self.call_lua_json("list locations", "list_locations", Vec::new())
    }

    /// Lists every recorded deity relationship of known living fortress residents.
    pub(crate) fn list_deities(&self, query: &DeityQuery) -> Result<Value, String> {
        query.validate()?;
        let arguments = serde_json::to_string(query)
            .map_err(|error| format!("Could not encode deity filters: {error}"))?;
        let mut result = self.call_lua_json("list deities", "list_deities", vec![arguments])?;
        restore_empty_list(&mut result["deities"]);
        if let Some(deities) = result["deities"].as_array_mut() {
            for deity in deities {
                if let Some(worshippers) = deity.get_mut("worshippers") {
                    restore_empty_list(worshippers);
                }
            }
        }
        Ok(result)
    }

    /// Work-detail assignment configuration, optionally filtered by name/labor
    /// or restricted to details relevant to a known resident.
    pub fn list_work_details(
        &self,
        search: Option<&str>,
        labor: Option<&str>,
        unit_id: Option<i32>,
        offset: usize,
        limit: usize,
    ) -> Result<Value, String> {
        check_page(limit)?;
        if offset > MAX_WORK_DETAIL_OFFSET {
            return Err("offset exceeds the maximum supported list index.".to_owned());
        }
        if unit_id.is_some_and(|id| id < 0) {
            return Err("unit_id must be a non-negative known resident ID.".to_owned());
        }
        let mut result = self.call_lua_json(
            "list work details",
            "list_work_details",
            vec![
                search.unwrap_or_default().to_owned(),
                unit_id.map(|id| id.to_string()).unwrap_or_default(),
                labor.unwrap_or_default().to_owned(),
                offset.to_string(),
                limit.to_string(),
            ],
        )?;
        restore_work_detail_lists(&mut result);
        Ok(result)
    }

    /// Known residents with a current native enablement for one labor, plus
    /// the work details that apply to each resident.
    pub fn labor_coverage(
        &self,
        labor: &str,
        idle_only: bool,
        offset: usize,
        limit: usize,
    ) -> Result<Value, String> {
        check_page(limit)?;
        if offset > MAX_WORK_DETAIL_OFFSET {
            return Err("offset exceeds the maximum supported list index.".to_owned());
        }
        let mut result = self.call_lua_json(
            "check labor coverage",
            "labor_coverage",
            vec![
                labor.to_owned(),
                idle_only.to_string(),
                offset.to_string(),
                limit.to_string(),
            ],
        )?;
        restore_empty_list(&mut result["covering_details"]);
        restore_empty_list(&mut result["residents"]);
        if let Some(residents) = result["residents"].as_array_mut() {
            for resident in residents {
                restore_empty_list(&mut resident["applicable_details"]);
            }
        }
        Ok(result)
    }

    /// A page of fortress manager/work orders and their stored conditions.
    pub fn list_work_orders(
        &self,
        search: Option<&str>,
        offset: usize,
        limit: usize,
        detail: ListDetail,
        id: Option<i32>,
    ) -> Result<Value, String> {
        check_page(limit)?;
        check_list_id(id)?;
        if offset > MAX_WORK_ORDER_OFFSET {
            return Err("offset exceeds the maximum supported list index.".to_owned());
        }
        let mut result = self.call_lua_json(
            "list work orders",
            "list_work_orders",
            vec![
                search.unwrap_or_default().to_owned(),
                offset.to_string(),
                limit.to_string(),
                detail.as_str().to_owned(),
                id.map(|id| id.to_string()).unwrap_or_default(),
            ],
        )?;
        restore_work_order_lists(&mut result);
        Ok(result)
    }

    /// Looks up a reaction definition by exact code or by text search.
    pub fn get_reaction(
        &self,
        code: Option<&str>,
        search: Option<&str>,
        available_only: bool,
        offset: usize,
        limit: usize,
    ) -> Result<Value, String> {
        check_page(limit)?;
        if offset > MAX_WORK_ORDER_OFFSET {
            return Err("offset exceeds the maximum supported list index.".to_owned());
        }
        let mut result = self.call_lua_json(
            "get reaction",
            "get_reaction",
            vec![
                code.unwrap_or_default().to_owned(),
                search.unwrap_or_default().to_owned(),
                available_only.to_string(),
                offset.to_string(),
                limit.to_string(),
            ],
        )?;
        restore_reaction_lists(&mut result);
        Ok(result)
    }

    /// A page of workshops and furnaces (see `list_workshops` in the Lua module).
    pub fn list_workshops(
        &self,
        name: Option<&str>,
        only_with_jobs: bool,
        offset: usize,
        limit: usize,
    ) -> Result<Value, String> {
        check_page(limit)?;
        let mut result = self.call_lua_json(
            "list workshops",
            "list_workshops",
            vec![
                name.unwrap_or_default().to_owned(),
                only_with_jobs.to_string(),
                offset.to_string(),
                limit.to_string(),
            ],
        )?;
        restore_workshop_lists(&mut result);
        Ok(result)
    }

    /// Combines the read-only evidence needed to diagnose a blocked production
    /// order without inferring a root cause that DF does not expose.
    pub fn diagnose_production_block(
        &self,
        search: Option<&str>,
        workshop_id: Option<i64>,
        order_id: Option<i64>,
    ) -> Result<Value, String> {
        validate_production_selector(search, workshop_id, order_id)?;

        let mut result = self.call_lua_json(
            "diagnose production",
            "diagnose_production_block",
            vec![
                search.unwrap_or_default().to_owned(),
                workshop_id.map(|id| id.to_string()).unwrap_or_default(),
                order_id.map(|id| id.to_string()).unwrap_or_default(),
            ],
        )?;
        restore_workshop_lists(&mut result);
        restore_work_order_lists(&mut result);
        restore_production_stock_lists(&mut result);
        let workshops = result["workshops"]
            .as_array()
            .ok_or("Production diagnostic returned invalid workshops.")?;
        let orders = result["work_orders"]
            .as_array()
            .ok_or("Production diagnostic returned invalid work orders.")?;
        result["signals"] = json!(production_block_signals(workshops, orders));
        Ok(result)
    }

    /// Counts of the other building kinds.
    pub fn building_counts(&self) -> Result<Value, String> {
        self.call_lua_json("count buildings", "building_counts", Vec::new())
    }

    /// Which DFHack automation helpers (autofarm, tailor, autotraining...) are on.
    pub fn dfhack_automation(&self) -> Result<Value, String> {
        self.call_lua_json(
            "read DFHack automation status",
            "dfhack_automation",
            Vec::new(),
        )
    }

    /// Citizens in a strange mood: demands, deliveries, workshop and time left.
    pub fn strange_moods(&self) -> Result<Value, String> {
        self.call_lua_json("list strange moods", "strange_moods", Vec::new())
    }

    /// Returns a page of item groups (see `search_items` in the Lua module).
    pub fn search_items(
        &self,
        search: Option<&str>,
        item_type: Option<&str>,
        offset: usize,
        limit: usize,
    ) -> Result<Value, String> {
        if !(1..=MAX_ITEM_PAGE_SIZE).contains(&limit) {
            return Err(format!(
                "The page size must be between 1 and {MAX_ITEM_PAGE_SIZE}."
            ));
        }
        let reply = self
            .with_client(
                "Could not search items (is the DFCompanion Lua module installed?)",
                |client| {
                    client.core().run_lua(CoreRunLuaRequest {
                        module: LUA_MODULE.to_owned(),
                        function: "search_items".to_owned(),
                        arguments: self.with_session(vec![
                            search.unwrap_or_default().to_owned(),
                            item_type.unwrap_or_default().to_owned(),
                            offset.to_string(),
                            limit.to_string(),
                        ]),
                    })
                },
            )?
            .reply
            .value;
        let value: Value = serde_json::from_str(&reply.concat())
            .map_err(|error| format!("Could not parse the item search: {error}"))?;
        match value.get("error").and_then(Value::as_str) {
            Some(message) => Err(message.to_owned()),
            None => Ok(value),
        }
    }

    /// Returns a page of the known creatures in one group of the game's
    /// Creatures screen, optionally restricted to rows whose name, race, or
    /// profession contains `search` (case-insensitive).
    pub fn list_creatures(
        &self,
        group: CreatureGroup,
        offset: usize,
        limit: usize,
        search: Option<&str>,
    ) -> Result<Value, String> {
        if !(1..=MAX_CREATURE_PAGE_SIZE).contains(&limit) {
            return Err(format!(
                "The page size must be between 1 and {MAX_CREATURE_PAGE_SIZE}."
            ));
        }
        let creatures = self.known_creatures(None)?;
        let search = search.map(str::to_lowercase).filter(|s| !s.is_empty());
        let matching = creatures
            .rows(group)
            .iter()
            .filter(|row| search.as_deref().is_none_or(|s| matches_search(row, s)))
            .cloned()
            .collect::<Vec<_>>();
        page_result(group, &matching, offset, limit)
    }
}

fn check_list_id(id: Option<i32>) -> Result<(), String> {
    if id.is_some_and(|id| id < 0) {
        return Err("id must be non-negative.".to_owned());
    }
    Ok(())
}

fn check_page(limit: usize) -> Result<(), String> {
    if (1..=MAX_ITEM_PAGE_SIZE).contains(&limit) {
        Ok(())
    } else {
        Err(format!(
            "The page size must be between 1 and {MAX_ITEM_PAGE_SIZE}."
        ))
    }
}

/// Builds one page of `rows`, dropping trailing rows until the reply fits the
/// size limit.
fn page_result(
    group: CreatureGroup,
    rows: &[Value],
    offset: usize,
    limit: usize,
) -> Result<Value, String> {
    let total = rows.len();
    let counts_by_race = count_by_race(rows);
    let idle_count = rows.iter().filter(|row| row["idle"] == json!(true)).count();
    let mut page = rows
        .iter()
        .skip(offset)
        .take(limit)
        .map(tidy_row)
        .collect::<Vec<_>>();
    loop {
        let next_offset = offset.saturating_add(page.len());
        let mut result = json!({
            "group": group.label(),
            "total_matching": total,
            "counts_by_race": &counts_by_race,
            "offset": offset,
            "returned": page.len(),
            "creatures": &page,
        });
        if group == CreatureGroup::Residents {
            result["idle_count"] = json!(idle_count);
        }
        if next_offset < total {
            result["next_offset"] = json!(next_offset);
        }
        if result.to_string().len() <= MAX_CREATURE_REPLY_BYTES {
            return Ok(result);
        }
        if page.is_empty() {
            return Err("A creature-list response exceeded the 12 KiB size limit.".to_owned());
        }
        page.pop();
    }
}

fn is_link_failure(error: &dfhack_remote::Error) -> bool {
    matches!(
        error,
        dfhack_remote::Error::CommunicationFailure(_) | dfhack_remote::Error::ProtocolError(_)
    )
}

fn parse_lua_boolean_result(result: &str, function: &str) -> Result<bool, String> {
    match result.trim() {
        "true" => Ok(true),
        "false" => Ok(false),
        other => Err(format!(
            "DFHack Lua function {function} returned an invalid boolean result: {other:?}"
        )),
    }
}

fn notify_version_warning(
    warning: Option<String>,
    previous_warning: &mut Option<String>,
    notifier: &Notifier,
) {
    if warning == *previous_warning {
        return;
    }
    match warning {
        Some(warning) => {
            notifier.notify(DisplayMessage::new(
                DisplayMessageKind::Warning,
                warning.clone(),
            ));
            *previous_warning = Some(warning);
        }
        None => *previous_warning = None,
    }
}

fn version_mismatch_warning(
    dwarf_fortress_version: Option<&str>,
    dfhack_version: Option<&str>,
) -> Option<String> {
    let mut differences = Vec::new();
    if let Some(actual) = dwarf_fortress_version {
        if actual != TESTED_DWARF_FORTRESS_VERSION {
            differences.push(format!(
                "Dwarf Fortress {actual} (tested with {TESTED_DWARF_FORTRESS_VERSION})"
            ));
        }
    } else {
        differences.push("Dwarf Fortress version could not be verified".to_owned());
    }
    if let Some(actual) = dfhack_version {
        if actual != TESTED_DFHACK_VERSION {
            differences.push(format!(
                "DFHack {actual} (tested with {TESTED_DFHACK_VERSION})"
            ));
        }
    } else {
        differences.push("DFHack version could not be verified".to_owned());
    }
    (!differences.is_empty()).then(|| {
        format!(
            "Version compatibility warning: {}. Continuing the read-only query; results may be incomplete or inaccurate.",
            differences.join(", ")
        )
    })
}

/// Checks a game date in any form [`crate::df_time::Timestamp`] accepts: the
/// sortable `YYYYY-MM-DDFHH:MM:SS`, a bare date, or the legacy `YYYY-MM-DD:T`.
pub(crate) fn validate_game_date(value: &str) -> Result<(), String> {
    value
        .parse::<crate::df_time::Timestamp>()
        .map(|_| ())
        .map_err(|error| format!("\"{value}\" is not a game date: {error}"))
}

/// Converts a validated game date to ticks since year 0, matching the game's
/// `cur_year * 403200 + cur_year_tick`.
pub(crate) fn game_date_to_tick(value: &str) -> Option<u64> {
    value
        .parse::<crate::df_time::Timestamp>()
        .ok()
        .map(|timestamp| u64::try_from(timestamp.absolute_ticks()).unwrap_or(0))
}

#[cfg(test)]
mod tests;
