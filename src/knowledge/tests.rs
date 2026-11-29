use super::*;

fn article() -> Article {
    Article {
        id: "test-draft".into(),
        title: "Test draft".into(),
        sources: vec!["Source citation".into()],
        keywords: vec!["synonym".into()],
        text: "Relevant mechanic".into(),
    }
}

fn directory() -> PathBuf {
    std::env::temp_dir().join(format!("dfcompanion-kb-{}", rand::random::<u64>()))
}

#[test]
fn should_create_research_subdirectories_when_base_does_not_exist() {
    let path = directory();
    let base = KnowledgeBase::load_for_research(Some(path.clone())).unwrap();
    assert_eq!(base.directory(), Some(path.join("drafts").as_path()));
    assert!(path.join("drafts").is_dir());
    assert!(path.join("tool-suggestions").is_dir());
    fs::remove_dir_all(path).unwrap();
}

#[test]
fn should_report_failure_when_suggestions_directory_cannot_be_created() {
    let path = directory();
    fs::create_dir_all(&path).unwrap();
    fs::write(path.join("tool-suggestions"), "not a directory").unwrap();
    let error = KnowledgeBase::load_for_research(Some(path.clone())).unwrap_err();
    assert!(error.contains("Could not create tool-suggestions directory"));
    fs::remove_dir_all(path).unwrap();
}

#[test]
fn should_round_trip_markdown_metadata_and_body() {
    let value = article();
    assert_eq!(
        Article::from_markdown(&value.to_markdown().unwrap()).unwrap(),
        value
    );
}

#[test]
fn should_reload_edited_and_deleted_draft_files() {
    let path = directory();
    let base = KnowledgeBase::load(Some(path.clone())).unwrap();
    base.save_candidates(&[article()], true).unwrap();
    let file = path.join("test-draft.md");
    let mut edited = article();
    edited.text = "Changed mechanic".into();
    fs::write(&file, edited.to_markdown().unwrap()).unwrap();
    assert!(base.refresh().unwrap().is_empty());
    assert_eq!(base.read("test-draft").unwrap(), edited);
    fs::remove_file(file).unwrap();
    base.refresh().unwrap();
    assert!(base.read("test-draft").is_err());
    fs::remove_dir(path).unwrap();
}

#[test]
fn should_exclude_sources_from_search_results() {
    let path = directory();
    let base = KnowledgeBase::load(Some(path.clone())).unwrap();
    base.save_candidates(&[article()], true).unwrap();
    assert!(base.search("citation").unwrap().is_empty());
    fs::remove_file(path.join("test-draft.md")).unwrap();
    fs::remove_dir(path).unwrap();
}

#[test]
fn should_find_article_when_query_uses_plural_of_singular_body_term() {
    let path = directory();
    let base = KnowledgeBase::load(Some(path.clone())).unwrap();
    let mut singular = article();
    singular.id = "death-note".into();
    singular.keywords = Vec::new();
    singular.text = "A death can go unreported.".into();
    base.save_candidates(&[singular.clone()], true).unwrap();
    assert!(base.search("deaths").unwrap().contains(&singular));
    fs::remove_file(path.join("death-note.md")).unwrap();
    fs::remove_dir(path).unwrap();
}

#[test]
fn should_not_match_substring_inside_unrelated_word() {
    let path = directory();
    let base = KnowledgeBase::load(Some(path.clone())).unwrap();
    let mut unrelated = article();
    unrelated.id = "unrelated-note".into();
    unrelated.keywords = Vec::new();
    unrelated.text = "The workshop was refueled yesterday.".into();
    base.save_candidates(&[unrelated.clone()], true).unwrap();
    assert!(!base.search("fuel").unwrap().contains(&unrelated));
    fs::remove_file(path.join("unrelated-note.md")).unwrap();
    fs::remove_dir(path).unwrap();
}

#[test]
fn should_boost_results_with_matching_keyword() {
    let path = directory();
    let base = KnowledgeBase::load(Some(path.clone())).unwrap();
    let mut keyworded = article();
    keyworded.id = "keyworded-note".into();
    keyworded.keywords = vec!["timeline".into()];
    keyworded.text = "Save names change under some conditions.".into();
    let mut plain = article();
    plain.id = "plain-note".into();
    plain.keywords = Vec::new();
    plain.text = "Timeline is mentioned only once in passing here.".into();
    base.save_candidates(&[keyworded.clone(), plain.clone()], true)
        .unwrap();
    assert_eq!(base.search("timeline").unwrap(), vec![keyworded, plain]);
    fs::remove_file(path.join("keyworded-note.md")).unwrap();
    fs::remove_file(path.join("plain-note.md")).unwrap();
    fs::remove_dir(path).unwrap();
}

#[test]
fn should_preserve_other_drafts_when_one_file_is_invalid() {
    let path = directory();
    let base = KnowledgeBase::load(Some(path.clone())).unwrap();
    base.save_candidates(&[article()], true).unwrap();
    fs::write(path.join("bad.md"), "invalid").unwrap();
    assert_eq!(base.refresh().unwrap().len(), 1);
    assert_eq!(base.read("test-draft").unwrap(), article());
    fs::remove_file(path.join("bad.md")).unwrap();
    fs::remove_file(path.join("test-draft.md")).unwrap();
    fs::remove_dir(path).unwrap();
}

#[test]
fn should_not_overwrite_existing_draft_when_file_appears_after_staging() {
    let path = directory();
    let base = KnowledgeBase::load(Some(path.clone())).unwrap();
    base.stage_candidates(&[article()], true).unwrap();
    let file = path.join("test-draft.md");
    fs::write(&file, "existing file").unwrap();
    assert!(base.persist_candidates().is_err());
    assert_eq!(fs::read_to_string(&file).unwrap(), "existing file");
    assert_eq!(base.read("test-draft").unwrap(), article());
    fs::remove_file(file).unwrap();
    fs::remove_dir(path).unwrap();
}

#[test]
fn should_save_other_pending_drafts_when_one_write_fails() {
    let path = directory();
    let base = KnowledgeBase::load(Some(path.clone())).unwrap();
    let blocked = article();
    let mut other = article();
    other.id = "z-other".into();
    base.stage_candidates(&[blocked, other.clone()], true)
        .unwrap();
    fs::write(path.join("test-draft.md"), "existing file").unwrap();
    assert!(base.persist_candidates().is_err());
    assert_eq!(
        Article::from_markdown(&fs::read_to_string(path.join("z-other.md")).unwrap()).unwrap(),
        other
    );
    fs::remove_file(path.join("test-draft.md")).unwrap();
    fs::remove_file(path.join("z-other.md")).unwrap();
    fs::remove_dir(path).unwrap();
}

#[test]
fn should_save_research_draft_when_another_pending_draft_cannot_be_saved() {
    let path = directory();
    let base = KnowledgeBase::load(Some(path.clone())).unwrap();
    base.stage_candidates(&[article()], true).unwrap();
    fs::write(path.join("test-draft.md"), "existing file").unwrap();
    let mut research = article();
    research.id = "research".into();
    let saved = base.save_research_draft(research.clone()).unwrap();
    assert_eq!(
        Article::from_markdown(&fs::read_to_string(&saved).unwrap()).unwrap(),
        research
    );
    fs::remove_file(path.join("test-draft.md")).unwrap();
    fs::remove_file(saved).unwrap();
    fs::remove_dir(path).unwrap();
}

#[test]
fn should_parse_crlf_markdown() {
    let markdown = article().to_markdown().unwrap().replace('\n', "\r\n");
    assert_eq!(Article::from_markdown(&markdown).unwrap(), article());
}

/// Fixed (query, expected article id) pairs covering the bundled articles,
/// including deliberate plurals/paraphrases/synonyms the exact wording does
/// not already contain. This is the regression check for retrieval changes
/// (stemming, keywords, or eventually embeddings): every query here must
/// return its expected article somewhere in the top 5 results.
const RETRIEVAL_CASES: &[(&str, &str)] = &[
    ("zones", "zones-and-locations"),
    ("locations", "zones-and-locations"),
    ("what is a location", "zones-and-locations"),
    ("fuel", "fuel-and-magma-workshops"),
    ("magma workshop", "fuel-and-magma-workshops"),
    ("recipes requiring fuel", "fuel-and-magma-workshops"),
    ("death", "death-announcements"),
    ("deaths", "death-announcements"),
    ("died", "death-announcements"),
    ("missing death announcement", "death-announcements"),
];

#[test]
fn should_find_expected_bundled_article_for_each_retrieval_case() {
    let base = KnowledgeBase::load(None).unwrap();
    for (query, expected_id) in RETRIEVAL_CASES {
        let results = base.search(query).unwrap();
        let top: Vec<_> = results.iter().take(5).map(|article| &article.id).collect();
        assert!(
            top.iter().any(|id| *id == expected_id),
            "query {query:?} did not return {expected_id:?} in the top 5: {top:?}"
        );
    }
}
