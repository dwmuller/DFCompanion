use serde::{Deserialize, Serialize};
use std::sync::{
    atomic::{AtomicU64, Ordering},
    Arc,
};

pub const MAX_NOTES: usize = 200;
pub const MAX_NOTE_TEXT_BYTES: usize = 16 * 1024;
pub const MAX_APPEND_ONLY_NOTE_TEXT_BYTES: usize = 128 * 1024;
pub const MAX_NOTES_BYTES: usize = 1024 * 1024;
pub const FORT_HISTORY_ID: &str = "fort-history";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum NoteSource {
    Player,
    Companion,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Note {
    id: String,
    text: String,
    source: NoteSource,
    #[serde(default)]
    append_only: bool,
}

impl Note {
    pub fn new(id: String, text: String, source: NoteSource) -> Result<Self, String> {
        let note = Self {
            id,
            text,
            source,
            append_only: false,
        };
        note.validate()?;
        Ok(note)
    }

    pub fn id(&self) -> &str {
        &self.id
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn source(&self) -> NoteSource {
        self.source
    }

    pub fn append_only(&self) -> bool {
        self.append_only
    }

    fn fort_history() -> Self {
        Self {
            id: FORT_HISTORY_ID.to_owned(),
            text: String::new(),
            source: NoteSource::Companion,
            append_only: true,
        }
    }

    pub fn excerpt(&self, limit: usize) -> NoteExcerpt<'_> {
        let total_chars = self.text.chars().count();
        let offset = if self.append_only {
            total_chars.saturating_sub(limit)
        } else {
            0
        };
        NoteExcerpt {
            id: self.id(),
            source: self.source,
            append_only: self.append_only,
            text: self.text.chars().skip(offset).take(limit).collect(),
            offset,
            total_chars,
            truncated: total_chars > limit,
        }
    }

    fn appended(&self, text: &str) -> Result<Self, String> {
        if text.trim().is_empty() {
            return Err("Appended note text cannot be empty.".to_owned());
        }
        let separator = if self.text.is_empty() { "" } else { "\n\n" };
        let limit = self.text_limit();
        if self
            .text
            .len()
            .saturating_add(separator.len())
            .saturating_add(text.len())
            > limit
        {
            return Err(format!("Note text exceeds the {limit}-byte limit."));
        }
        let mut note = self.clone();
        note.text.push_str(separator);
        note.text.push_str(text);
        note.validate()?;
        Ok(note)
    }

    fn text_limit(&self) -> usize {
        if self.append_only {
            MAX_APPEND_ONLY_NOTE_TEXT_BYTES
        } else {
            MAX_NOTE_TEXT_BYTES
        }
    }

    fn numeric_id(&self) -> Option<u64> {
        parse_id(&self.id)
    }
}

#[derive(Serialize)]
pub struct NoteExcerpt<'a> {
    id: &'a str,
    source: NoteSource,
    append_only: bool,
    pub text: String,
    pub offset: usize,
    pub total_chars: usize,
    pub truncated: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Notes(Vec<Note>);

impl Notes {
    pub fn with_fort_history() -> Self {
        Self(vec![Note::fort_history()])
    }

    /// Adds the reserved history without guessing which existing note is a diary.
    pub fn ensure_fort_history(&mut self) -> Result<(), String> {
        if self.find(FORT_HISTORY_ID).is_none() {
            self.add(Note::fort_history())?;
        }
        Ok(())
    }

    #[cfg(test)]
    pub(crate) fn from_records(records: Vec<Note>) -> Result<Self, String> {
        let notes = Self(records);
        notes.validate()?;
        Ok(notes)
    }
}

/// A turn-local notebook. Mutations are applied to the live notebook only
/// after the turn succeeds.
#[derive(Clone, Debug)]
pub struct NoteWorkspace {
    notes: Notes,
    changes: Vec<NoteChange>,
    next_id: Arc<AtomicU64>,
}

#[derive(Clone, Debug)]
enum NoteChange {
    Put(Note),
    Delete(String),
    Append { id: String, text: String },
}

impl NoteWorkspace {
    pub fn new(notes: Notes, next_id: Arc<AtomicU64>) -> Self {
        Self {
            notes,
            changes: Vec::new(),
            next_id,
        }
    }

    pub fn notes(&self) -> &Notes {
        &self.notes
    }

    pub fn create(&mut self, text: String) -> Result<Note, String> {
        validate_text(&text, MAX_NOTE_TEXT_BYTES, false)?;
        let id = self
            .next_id
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |id| id.checked_add(1))
            .map_err(|_| "The note ID space is exhausted.".to_owned())?;
        let note = Note::new(format!("n{id}"), text, NoteSource::Companion)?;
        self.notes.add(note.clone())?;
        self.changes.push(NoteChange::Put(note.clone()));
        Ok(note)
    }

    pub fn edit(&mut self, id: &str, text: String) -> Result<Note, String> {
        let original = self
            .notes
            .find(id)
            .ok_or_else(|| format!("Note {id} was not found."))?;
        if original.source != NoteSource::Companion {
            return Err("The companion cannot edit player-sourced notes.".to_owned());
        }
        if original.append_only {
            return Err(
                "Append-only notes cannot be replaced; use append_note for corrections.".to_owned(),
            );
        }
        let note = Note::new(id.to_owned(), text, NoteSource::Companion)?;
        let mut candidate = self.notes.clone();
        candidate.remove(id);
        candidate.add(note.clone())?;
        self.notes = candidate;
        self.changes.push(NoteChange::Put(note.clone()));
        Ok(note)
    }

    pub fn delete(&mut self, id: &str) -> Result<(), String> {
        let note = self
            .notes
            .find(id)
            .ok_or_else(|| format!("Note {id} was not found."))?;
        if note.source != NoteSource::Companion {
            return Err("The companion cannot delete player-sourced notes.".to_owned());
        }
        if note.append_only {
            return Err("The companion cannot delete append-only notes.".to_owned());
        }
        self.notes.remove(id);
        self.changes.push(NoteChange::Delete(id.to_owned()));
        Ok(())
    }

    pub fn append(&mut self, id: &str, text: String) -> Result<Note, String> {
        let original = self
            .notes
            .find(id)
            .ok_or_else(|| format!("Note {id} was not found."))?;
        if original.source != NoteSource::Companion {
            return Err("The companion cannot append to player-sourced notes.".to_owned());
        }
        let note = self.notes.append(id, &text)?;
        self.changes.push(NoteChange::Append {
            id: id.to_owned(),
            text,
        });
        Ok(note)
    }

    pub fn has_changes(&self) -> bool {
        !self.changes.is_empty()
    }

    /// Commits staged operations in order. A later commit wins if the player
    /// changed the same editable companion note during the turn. Appends use
    /// current text; the chat-session event loop serializes these commits.
    pub fn commit(&self, current: &Notes) -> Result<Notes, String> {
        let mut result = current.clone();
        for change in &self.changes {
            let id = match change {
                NoteChange::Put(note) => note.id(),
                NoteChange::Delete(id) => id,
                NoteChange::Append { id, .. } => id,
            };
            if result
                .find(id)
                .is_some_and(|note| note.source == NoteSource::Player)
            {
                return Err(format!("Cannot overwrite player-sourced note {id}."));
            }
            match change {
                NoteChange::Append { text, .. } => {
                    result.append(id, text)?;
                }
                NoteChange::Put(_) | NoteChange::Delete(_) => {
                    if result.find(id).is_some_and(|note| note.append_only) {
                        return Err(format!("Cannot replace or delete append-only note {id}."));
                    }
                    result.remove(id);
                    if let NoteChange::Put(note) = change {
                        result.add(note.clone())?;
                    }
                }
            }
        }
        Ok(result)
    }
}

impl Notes {
    pub fn iter(&self) -> impl Iterator<Item = &Note> {
        self.0.iter()
    }

    pub fn find(&self, id: &str) -> Option<&Note> {
        self.0.iter().find(|note| note.id == id)
    }

    pub fn add(&mut self, note: Note) -> Result<(), String> {
        note.validate()?;
        if self.find(&note.id).is_some() {
            return Err(format!("Note {} already exists.", note.id));
        }
        if note.id != FORT_HISTORY_ID
            && self
                .0
                .iter()
                .filter(|note| note.id != FORT_HISTORY_ID)
                .count()
                >= MAX_NOTES
        {
            return Err(format!(
                "The notebook is full (maximum {MAX_NOTES} ordinary notes plus fortress history)."
            ));
        }

        let mut candidate = self.0.clone();
        candidate.push(note);
        validate_records(&candidate)?;
        self.0 = candidate;
        Ok(())
    }

    pub fn remove(&mut self, id: &str) -> Option<Note> {
        let index = self.0.iter().position(|note| note.id == id)?;
        Some(self.0.remove(index))
    }

    /// Player removal empties the predefined history but keeps its protected identity.
    pub fn forget(&mut self, id: &str) -> Option<Note> {
        if id == FORT_HISTORY_ID {
            let note = self.0.iter_mut().find(|note| note.id == id)?;
            Some(std::mem::replace(note, Note::fort_history()))
        } else {
            self.remove(id)
        }
    }

    fn append(&mut self, id: &str, text: &str) -> Result<Note, String> {
        let index = self
            .0
            .iter()
            .position(|note| note.id == id)
            .ok_or_else(|| format!("Note {id} was not found."))?;
        let note = self.0[index].appended(text)?;
        let mut candidate = self.clone();
        candidate.0[index] = note.clone();
        candidate.validate()?;
        *self = candidate;
        Ok(note)
    }

    pub fn next_id_floor(&self) -> Result<u64, String> {
        let highest = self
            .0
            .iter()
            .filter(|note| note.id != FORT_HISTORY_ID)
            .map(|note| {
                note.numeric_id()
                    .ok_or_else(|| format!("Invalid note ID {:?}.", note.id))
            })
            .collect::<Result<Vec<_>, _>>()?
            .into_iter()
            .max();
        highest.map_or(Ok(1), |id| {
            id.checked_add(1)
                .ok_or_else(|| "The note ID space is exhausted.".to_owned())
        })
    }

    /// Keeps player notes from the current state and companion notes from the
    /// state before the rolled-back turn.
    pub fn merged_for_rollback(&self, before: &Notes) -> Notes {
        let mut records: Vec<Note> = self
            .0
            .iter()
            .filter(|note| note.source == NoteSource::Player)
            .cloned()
            .collect();
        for note in before
            .0
            .iter()
            .filter(|note| note.source == NoteSource::Companion)
        {
            if !records.iter().any(|existing| existing.id == note.id) {
                records.push(note.clone());
            }
        }
        records.sort_by_key(|note| note.numeric_id().unwrap_or(u64::MAX));
        Notes(records)
    }

    pub fn validate(&self) -> Result<(), String> {
        validate_records(&self.0)
    }
}

impl Note {
    fn validate(&self) -> Result<(), String> {
        validate_id(&self.id)?;
        if self.id == FORT_HISTORY_ID && (!self.append_only || self.source != NoteSource::Companion)
        {
            return Err("fort-history must be an append-only companion note.".to_owned());
        }
        validate_text(&self.text, self.text_limit(), self.append_only)
    }
}

fn validate_records(records: &[Note]) -> Result<(), String> {
    if records
        .iter()
        .filter(|note| note.id != FORT_HISTORY_ID)
        .count()
        > MAX_NOTES
    {
        return Err(format!(
            "Saved notebook has too many notes ({}; maximum {MAX_NOTES}).",
            records.len()
        ));
    }
    let mut ids = std::collections::HashSet::with_capacity(records.len());
    for note in records {
        note.validate()?;
        if !ids.insert(note.id.as_str()) {
            return Err(format!(
                "Saved notebook contains duplicate note ID {}.",
                note.id
            ));
        }
    }
    let bytes = serde_json::to_vec(records)
        .map_err(|error| format!("Could not serialize notebook: {error}"))?
        .len();
    if bytes > MAX_NOTES_BYTES {
        return Err(format!(
            "Notebook exceeds the {MAX_NOTES_BYTES}-byte limit."
        ));
    }
    Ok(())
}

fn validate_id(id: &str) -> Result<(), String> {
    if id != FORT_HISTORY_ID && parse_id(id).is_none() {
        return Err(format!(
            "Invalid note ID {id:?}; expected n followed by a positive integer."
        ));
    }
    Ok(())
}

fn parse_id(id: &str) -> Option<u64> {
    let number = id.strip_prefix('n')?;
    if number.is_empty() || (number.len() > 1 && number.starts_with('0')) {
        return None;
    }
    let value = number.parse::<u64>().ok()?;
    (value > 0).then_some(value)
}

fn validate_text(text: &str, limit: usize, allow_empty: bool) -> Result<(), String> {
    if !allow_empty && text.trim().is_empty() {
        return Err("Note text cannot be empty.".to_owned());
    }
    if text.len() > limit {
        return Err(format!("Note text exceeds the {limit}-byte limit."));
    }
    Ok(())
}

#[cfg(test)]
mod tests;
