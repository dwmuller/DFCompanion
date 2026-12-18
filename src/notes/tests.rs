use super::*;

pub(crate) fn from_records(records: Vec<Note>) -> Result<Notes, String> {
    let notes = Notes(records);
    notes.validate()?;
    Ok(notes)
}

fn note(id: &str, text: &str, source: NoteSource) -> Note {
    Note::new(id.to_owned(), text.to_owned(), source).unwrap()
}

#[test]
fn should_reject_invalid_or_duplicate_note_ids() {
    for id in ["", "n0", "n01", "note1", "n-1"] {
        assert!(Note::new(id.to_owned(), "text".to_owned(), NoteSource::Player).is_err());
    }
    let mut notes = Notes::default();
    notes.add(note("n1", "first", NoteSource::Player)).unwrap();
    assert!(notes
        .add(note("n1", "duplicate", NoteSource::Player))
        .unwrap_err()
        .contains("already exists"));
}

#[test]
fn should_reject_empty_and_oversized_note_text() {
    assert!(Note::new("n1".to_owned(), " \n".to_owned(), NoteSource::Player).is_err());
    assert!(Note::new(
        "n1".to_owned(),
        "x".repeat(MAX_NOTE_TEXT_BYTES + 1),
        NoteSource::Player
    )
    .is_err());
}

#[test]
fn should_keep_player_notes_and_restore_companion_notes_during_rollback() {
    let before = crate::notes::tests::from_records(vec![
        note("n1", "companion before", NoteSource::Companion),
        note("n2", "player before", NoteSource::Player),
    ])
    .unwrap();
    let current = crate::notes::tests::from_records(vec![
        note("n1", "companion edited by player", NoteSource::Companion),
        note("n2", "player updated", NoteSource::Player),
        note("n3", "new player note", NoteSource::Player),
        note("n4", "new companion note", NoteSource::Companion),
    ])
    .unwrap();
    let rolled_back = current.merged_for_rollback(&before);
    assert_eq!(
        rolled_back
            .iter()
            .map(|note| (note.id(), note.text()))
            .collect::<Vec<_>>(),
        vec![
            ("n1", "companion before"),
            ("n2", "player updated"),
            ("n3", "new player note")
        ]
    );
}

#[test]
fn should_advance_the_next_id_after_the_highest_remaining_note() {
    let notes =
        crate::notes::tests::from_records(vec![note("n7", "text", NoteSource::Player)]).unwrap();
    assert_eq!(notes.next_id_floor().unwrap(), 8);
    assert_eq!(Notes::default().next_id_floor().unwrap(), 1);
}

#[test]
fn should_apply_the_last_committed_companion_note_edit_after_player_deletion() {
    let current =
        crate::notes::tests::from_records(vec![note("n1", "before", NoteSource::Companion)])
            .unwrap();
    let mut workspace = NoteWorkspace::new(current.clone(), Arc::new(AtomicU64::new(2)));
    workspace.edit("n1", "after".to_owned()).unwrap();
    let mut deleted = current;
    deleted.remove("n1");
    let committed = workspace.commit(&deleted).unwrap();
    assert_eq!(committed.find("n1").unwrap().text(), "after");
}

#[test]
fn should_refuse_companion_changes_to_player_notes() {
    let notes =
        crate::notes::tests::from_records(vec![note("n1", "player", NoteSource::Player)]).unwrap();
    let mut workspace = NoteWorkspace::new(notes, Arc::new(AtomicU64::new(2)));
    assert!(workspace.edit("n1", "replacement".to_owned()).is_err());
    assert!(workspace.delete("n1").is_err());
    assert!(workspace.append("n1", "addition".to_owned()).is_err());
    assert!(!workspace.has_changes());
}

#[test]
fn should_consume_ids_without_committing_failed_turn_notes() {
    let allocator = Arc::new(AtomicU64::new(1));
    let current = Notes::default();
    let mut abandoned = NoteWorkspace::new(current.clone(), allocator.clone());
    abandoned.create("discarded".to_owned()).unwrap();
    let mut successful = NoteWorkspace::new(current.clone(), allocator);
    let note = successful.create("retained".to_owned()).unwrap();
    assert_eq!(note.id(), "n2");
    assert!(current.find("n1").is_none());
    assert!(successful.commit(&current).unwrap().find("n2").is_some());
}

#[test]
fn should_preserve_serialized_concurrent_appends_to_current_text() {
    for id in [FORT_HISTORY_ID, "n1"] {
        let mut current = Notes::with_fort_history();
        current
            .add(note("n1", "original", NoteSource::Companion))
            .unwrap();
        let initial = current.find(id).unwrap().text().to_owned();
        let allocator = Arc::new(AtomicU64::new(2));
        let mut first = NoteWorkspace::new(current.clone(), allocator.clone());
        let mut second = NoteWorkspace::new(current.clone(), allocator);
        first.append(id, "first".to_owned()).unwrap();
        second.append(id, "second".to_owned()).unwrap();
        second.append(id, "third".to_owned()).unwrap();
        let committed = second.commit(&first.commit(&current).unwrap()).unwrap();
        let expected = if initial.is_empty() {
            "first\n\nsecond\n\nthird".to_owned()
        } else {
            format!("{initial}\n\nfirst\n\nsecond\n\nthird")
        };
        assert_eq!(committed.find(id).unwrap().text(), expected);
        assert_eq!(current.find(id).unwrap().text(), initial);
    }
}

#[test]
fn should_reject_replacement_and_deletion_when_a_note_is_append_only() {
    let mut current =
        crate::notes::tests::from_records(vec![note("n1", "original", NoteSource::Companion)])
            .unwrap();
    let mut stale = NoteWorkspace::new(current.clone(), Arc::new(AtomicU64::new(2)));
    stale.edit("n1", "replacement".to_owned()).unwrap();
    current.0[0].append_only = true;
    assert!(stale.commit(&current).is_err());
    let mut protected = NoteWorkspace::new(current, Arc::new(AtomicU64::new(2)));
    assert!(protected.edit("n1", "replacement".to_owned()).is_err());
    assert!(protected.delete("n1").is_err());
    assert!(!protected.has_changes());
}

#[test]
fn should_enforce_larger_history_limits_without_truncating_text() {
    let mut workspace = NoteWorkspace::new(Notes::with_fort_history(), Arc::new(AtomicU64::new(1)));
    let text = "\0".repeat(MAX_APPEND_ONLY_NOTE_TEXT_BYTES);
    workspace.append(FORT_HISTORY_ID, text.clone()).unwrap();
    assert!(workspace
        .append(FORT_HISTORY_ID, "extra".to_owned())
        .is_err());
    assert_eq!(
        workspace.notes().find(FORT_HISTORY_ID).unwrap().text(),
        text
    );
    assert!(workspace.append(FORT_HISTORY_ID, " \n".to_owned()).is_err());
    let ordinary = workspace.create("ordinary".to_owned()).unwrap();
    assert!(workspace
        .append(ordinary.id(), "x".repeat(MAX_NOTE_TEXT_BYTES))
        .is_err());
}

#[test]
fn should_revalidate_capacity_when_a_concurrent_append_has_filled_history() {
    let mut initial = Note::fort_history();
    initial.text = "x".repeat(MAX_APPEND_ONLY_NOTE_TEXT_BYTES - 5);
    let current = crate::notes::tests::from_records(vec![initial]).unwrap();
    let mut first = NoteWorkspace::new(current.clone(), Arc::new(AtomicU64::new(1)));
    let mut second = first.clone();
    first.append(FORT_HISTORY_ID, "a".to_owned()).unwrap();
    second.append(FORT_HISTORY_ID, "b".to_owned()).unwrap();
    let committed = first.commit(&current).unwrap();
    assert!(second.commit(&committed).is_err());
    assert!(committed
        .find(FORT_HISTORY_ID)
        .unwrap()
        .text()
        .ends_with("\n\na"));
}

#[test]
fn should_seed_history_without_consuming_ids_or_replacing_legacy_diaries() {
    let mut notes: Notes =
        serde_json::from_str(r#"[{"id":"n5","text":"old diary","source":"companion"}]"#).unwrap();
    notes.ensure_fort_history().unwrap();
    let mut workspace = NoteWorkspace::new(notes, Arc::new(AtomicU64::new(6)));
    workspace
        .append(FORT_HISTORY_ID, "new history".to_owned())
        .unwrap();
    let mut restored: Notes =
        serde_json::from_str(&serde_json::to_string(workspace.notes()).unwrap()).unwrap();
    restored.ensure_fort_history().unwrap();
    assert_eq!(restored.find("n5").unwrap().text(), "old diary");
    assert!(!restored.find("n5").unwrap().append_only());
    assert_eq!(
        restored.find(FORT_HISTORY_ID).unwrap().text(),
        "new history"
    );
    assert!(restored.find(FORT_HISTORY_ID).unwrap().append_only());
    assert_eq!(restored.next_id_floor().unwrap(), 6);
    assert!(Note::new(
        FORT_HISTORY_ID.to_owned(),
        "unprotected".to_owned(),
        NoteSource::Companion
    )
    .is_err());
}
