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
    assert!(path.join("articles").is_dir());
    fs::remove_dir_all(path).unwrap();
}

#[test]
fn should_round_trip_markdown_metadata_and_body() {
    let value = article();
    assert_eq!(
        Article::from_markdown(Path::new("test-draft.md"), &value.to_markdown().unwrap()).unwrap(),
        value
    );
}

#[test]
fn should_derive_id_from_filename_without_id_metadata() {
    let text = article().to_markdown().unwrap();
    assert!(!text.contains("\nid = "));
    let parsed = Article::from_markdown(Path::new("renamed-article.md"), &text).unwrap();
    assert_eq!(parsed.id, "renamed-article");
    assert!(Article::from_markdown(Path::new("../Invalid Name.md"), &text).is_err());
}

#[test]
fn should_keep_promoted_articles_searchable_and_reload_edits_and_deletions() {
    let root = directory();
    let base = KnowledgeBase::load_for_research(Some(root.clone())).unwrap();
    let original = article();
    base.save_candidates(std::slice::from_ref(&original), true)
        .unwrap();
    let promoted = root.join("articles").join("test-draft.md");
    fs::rename(root.join("drafts").join("test-draft.md"), &promoted).unwrap();
    assert!(base.refresh().unwrap().is_empty());
    assert_eq!(base.read("test-draft").unwrap(), original);
    assert!(base.search("mechanic").unwrap().contains(&original));
    let mut edited = original;
    edited.text = "Updated promoted knowledge".into();
    fs::write(&promoted, edited.to_markdown().unwrap()).unwrap();
    assert!(base.refresh().unwrap().is_empty());
    assert_eq!(base.read("test-draft").unwrap(), edited);
    fs::remove_file(promoted).unwrap();
    base.refresh().unwrap();
    assert!(base.read("test-draft").is_err());
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn should_ignore_bundled_article_files_and_report_duplicate_dynamic_ids() {
    let root = directory();
    let base = KnowledgeBase::load_for_research(Some(root.clone())).unwrap();
    let bundled = base.bundled()[0].clone();
    fs::write(
        root.join("articles").join(format!("{}.md", bundled.id)),
        "ignored disk edit",
    )
    .unwrap();
    fs::write(
        root.join("articles").join("test-draft.md"),
        article().to_markdown().unwrap(),
    )
    .unwrap();
    fs::write(
        root.join("drafts").join("test-draft.md"),
        article().to_markdown().unwrap(),
    )
    .unwrap();
    let errors = base.refresh().unwrap();
    assert_eq!(errors.len(), 1);
    assert!(errors[0].contains("Duplicate article ID test-draft"));
    assert_eq!(base.read(&bundled.id).unwrap(), bundled);
    assert_eq!(
        base.search("Relevant mechanic")
            .unwrap()
            .iter()
            .filter(|a| a.id == "test-draft")
            .count(),
        1
    );
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn should_load_only_bundled_articles_when_research_is_disabled() {
    let base = KnowledgeBase::load_for_research(None).unwrap();
    assert!(!base.editing_enabled());
    assert_eq!(base.articles().unwrap(), base.bundled());
    assert!(base.refresh().unwrap().is_empty());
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
        Article::from_markdown(
            &path.join("z-other.md"),
            &fs::read_to_string(path.join("z-other.md")).unwrap()
        )
        .unwrap(),
        other
    );
    fs::remove_file(path.join("test-draft.md")).unwrap();
    fs::remove_file(path.join("z-other.md")).unwrap();
    fs::remove_dir(path).unwrap();
}

#[test]
fn should_parse_crlf_markdown() {
    let markdown = article().to_markdown().unwrap().replace('\n', "\r\n");
    assert_eq!(
        Article::from_markdown(Path::new("test-draft.md"), &markdown).unwrap(),
        article()
    );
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
    (
        "can raw fish be cooked without a fishery",
        "fish-preparation-and-cooking",
    ),
    ("pond turtle shells", "fish-preparation-and-cooking"),
    ("do cooked fish meals rot", "fish-preparation-and-cooking"),
    (
        "which stones are magma safe",
        "stone-categories-flux-fuel-iron-magma-safe",
    ),
    (
        "sheriff appointment requirements",
        "justice-system-and-sheriff-appointment",
    ),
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
