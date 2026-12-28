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

fn markdown(article: &Article) -> String {
    format!(
        "+++\ntitle = {:?}\nsources = {:?}\nkeywords = {:?}\n+++\n\n{}\n",
        article.title, article.sources, article.keywords, article.text
    )
}

fn directory() -> PathBuf {
    std::env::temp_dir().join(format!("dfcompanion-kb-{}", rand::random::<u64>()))
}

fn write_article(root: &Path, article: &Article) {
    fs::write(
        root.join("articles").join(format!("{}.md", article.id)),
        markdown(article),
    )
    .unwrap();
}

#[test]
fn should_create_only_articles_directory_when_research_base_does_not_exist() {
    let path = directory();
    let base = KnowledgeBase::load(Some(path.clone())).unwrap();
    assert!(base.live_loading_enabled());
    assert!(path.join("articles").is_dir());
    assert!(!path.join("drafts").exists());
    fs::remove_dir_all(path).unwrap();
}

#[test]
fn should_not_create_research_directory_in_read_only_mode() {
    let path = directory();
    assert!(KnowledgeBase::load_read_only(Some(path.clone())).is_err());
    assert!(!path.exists());
    fs::create_dir_all(path.join("articles")).unwrap();
    assert!(KnowledgeBase::load_read_only(Some(path.clone()))
        .unwrap()
        .live_loading_enabled());
    fs::remove_dir_all(path).unwrap();
}

#[test]
fn should_parse_markdown_metadata_and_body() {
    let value = article();
    assert_eq!(
        Article::from_markdown(Path::new("test-draft.md"), &markdown(&value)).unwrap(),
        value
    );
}

#[test]
fn should_derive_id_from_filename_without_id_metadata() {
    let text = markdown(&article());
    assert!(!text.contains("\nid = "));
    let parsed = Article::from_markdown(Path::new("renamed-article.md"), &text).unwrap();
    assert_eq!(parsed.id, "renamed-article");
    assert!(Article::from_markdown(Path::new("../Invalid Name.md"), &text).is_err());
}

#[test]
fn should_reload_added_edited_and_deleted_unbundled_articles() {
    let root = directory();
    let base = KnowledgeBase::load(Some(root.clone())).unwrap();
    let mut value = article();
    write_article(&root, &value);
    assert!(base.refresh().unwrap().is_empty());
    assert!(base.search("mechanic").unwrap().contains(&value));
    value.text = "Updated external knowledge".into();
    write_article(&root, &value);
    assert!(base.refresh().unwrap().is_empty());
    assert_eq!(base.read(&value.id).unwrap(), value);
    fs::remove_file(root.join("articles").join(format!("{}.md", value.id))).unwrap();
    base.refresh().unwrap();
    assert!(base.read(&value.id).is_err());
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn should_use_valid_disk_article_instead_of_bundled_article() {
    let root = directory();
    let base = KnowledgeBase::load(Some(root.clone())).unwrap();
    let mut updated = base.bundled[0].clone();
    updated.text = "Distinctive external replacement".into();
    write_article(&root, &updated);
    assert!(base.refresh().unwrap().is_empty());
    assert_eq!(base.read(&updated.id).unwrap(), updated);
    assert!(base.search("distinctive").unwrap().contains(&updated));
    assert_eq!(
        base.articles()
            .unwrap()
            .iter()
            .filter(|a| a.id == updated.id)
            .count(),
        1
    );
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn should_restore_bundled_article_when_disk_override_is_removed() {
    let root = directory();
    let base = KnowledgeBase::load(Some(root.clone())).unwrap();
    let bundled = base.bundled[0].clone();
    let mut updated = bundled.clone();
    updated.text = "Changed version".into();
    write_article(&root, &updated);
    base.refresh().unwrap();
    fs::remove_file(root.join("articles").join(format!("{}.md", bundled.id))).unwrap();
    base.refresh().unwrap();
    assert_eq!(base.read(&bundled.id).unwrap(), bundled);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn should_report_effective_changes_when_articles_and_overrides_change() {
    let root = directory();
    let base = KnowledgeBase::load(Some(root.clone())).unwrap();
    let before = base.articles().unwrap();
    let added = article();
    let mut override_article = base.bundled[0].clone();
    override_article.text = "Updated reference".into();
    write_article(&root, &added);
    write_article(&root, &override_article);
    base.refresh().unwrap();
    let edited = base.articles().unwrap();
    let changes = KnowledgeChanges::between(&before, &edited);
    assert_eq!(changes.articles[&added.id].change, "added");
    assert_eq!(changes.articles[&override_article.id].change, "updated");
    assert!(KnowledgeChanges::between(&edited, &edited).is_empty());

    fs::remove_file(root.join("articles").join(format!("{}.md", added.id))).unwrap();
    fs::remove_file(
        root.join("articles")
            .join(format!("{}.md", override_article.id)),
    )
    .unwrap();
    base.refresh().unwrap();
    let changes = KnowledgeChanges::between(&edited, &base.articles().unwrap());
    assert_eq!(changes.articles[&added.id].change, "removed");
    assert_eq!(changes.articles[&override_article.id].change, "updated");
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn should_mark_overflow_when_too_many_articles_change() {
    let after: Vec<_> = (0..MAX_REPORTED_CHANGES + 1)
        .map(|index| Article {
            id: format!("article-{index}"),
            ..article()
        })
        .collect();
    let changes = KnowledgeChanges::between(&[], &after);
    assert_eq!(changes.articles.len(), MAX_REPORTED_CHANGES);
    assert!(changes.additional_changes_omitted);
}

#[test]
fn should_reconcile_every_changed_article_in_bounded_batches() {
    let before = versions(&[article()]);
    let articles: Vec<_> = (0..35)
        .map(|index| Article {
            id: format!("article-{index}"),
            ..article()
        })
        .collect();
    let after = versions(&articles);
    let mut acknowledged = before.clone();
    let mut removed = false;
    let mut delivered = 0;
    loop {
        let changes = KnowledgeChanges::from_versions(&acknowledged, &after, &articles, 2);
        if changes.is_empty() {
            break;
        }
        assert!(changes.articles.len() <= 2);
        removed |= changes.articles.contains_key("test-draft");
        delivered += changes.articles.len();
        changes.apply_to(&mut acknowledged);
    }
    assert!(removed);
    assert_eq!(delivered, 36);
    assert_eq!(acknowledged, after);
}

#[test]
fn should_include_current_titles_only_when_articles_still_exist() {
    let removed = article();
    let mut updated = Article {
        id: "updated".into(),
        ..article()
    };
    let before = versions(&[removed, updated.clone()]);
    updated.title = "Updated title".into();
    let added = Article {
        id: "added".into(),
        title: "Added title".into(),
        ..article()
    };
    let current = vec![added, updated];
    let changes = KnowledgeChanges::from_versions(&before, &versions(&current), &current, 3);
    assert_eq!(
        changes.articles["added"].title.as_deref(),
        Some("Added title")
    );
    assert_eq!(
        changes.articles["updated"].title.as_deref(),
        Some("Updated title")
    );
    assert_eq!(changes.articles["test-draft"].title, None);
    assert!(
        !serde_json::to_value(&changes).unwrap()["articles"]["test-draft"]
            .as_object()
            .unwrap()
            .contains_key("title")
    );
}

#[test]
fn should_defer_version_tracking_when_a_disk_article_is_invalid() {
    let root = directory();
    let base = KnowledgeBase::load(Some(root.clone())).unwrap();
    let value = article();
    write_article(&root, &value);
    base.refresh().unwrap();
    fs::write(root.join("articles").join("test-draft.md"), "invalid").unwrap();
    base.refresh().unwrap();
    assert!(base.versions().is_err());
    write_article(&root, &value);
    base.refresh().unwrap();
    assert!(base.versions().unwrap().contains_key("test-draft"));
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn should_restore_the_same_fingerprint_when_an_article_is_reverted() {
    let original = article();
    let baseline = versions(std::slice::from_ref(&original));
    let mut changed = original.clone();
    changed.text = "Changed".into();
    assert_ne!(baseline, versions(std::slice::from_ref(&changed)));
    changed.text = original.text;
    assert_eq!(baseline, versions(&[changed]));
}

#[test]
fn should_report_invalid_override_and_restore_bundled_article() {
    let root = directory();
    let base = KnowledgeBase::load(Some(root.clone())).unwrap();
    let bundled = base.bundled[0].clone();
    let mut updated = bundled.clone();
    updated.text = "Changed version".into();
    write_article(&root, &updated);
    base.refresh().unwrap();
    fs::write(
        root.join("articles").join(format!("{}.md", bundled.id)),
        "invalid",
    )
    .unwrap();
    assert_eq!(base.refresh().unwrap().len(), 1);
    assert_eq!(base.read(&bundled.id).unwrap(), bundled);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn should_keep_loaded_articles_when_directory_cannot_be_read() {
    let root = directory();
    let base = KnowledgeBase::load(Some(root.clone())).unwrap();
    let value = article();
    write_article(&root, &value);
    base.refresh().unwrap();
    fs::rename(root.join("articles"), root.join("unavailable")).unwrap();
    assert!(base.refresh().is_err());
    assert_eq!(base.read(&value.id).unwrap(), value);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn should_load_only_bundled_articles_when_research_is_disabled() {
    let base = KnowledgeBase::load(None).unwrap();
    assert!(!base.live_loading_enabled());
    assert_eq!(base.articles().unwrap(), base.bundled);
    assert!(base.refresh().unwrap().is_empty());
}

#[test]
fn should_exclude_sources_from_search_results() {
    let path = directory();
    let base = KnowledgeBase::load(Some(path.clone())).unwrap();
    write_article(&path, &article());
    base.refresh().unwrap();
    assert!(base.search("citation").unwrap().is_empty());
    fs::remove_dir_all(path).unwrap();
}

#[test]
fn should_find_article_when_query_uses_plural_of_singular_body_term() {
    let path = directory();
    let base = KnowledgeBase::load(Some(path.clone())).unwrap();
    let mut singular = article();
    singular.id = "death-note".into();
    singular.keywords = Vec::new();
    singular.text = "A death can go unreported.".into();
    write_article(&path, &singular);
    base.refresh().unwrap();
    assert!(base.search("deaths").unwrap().contains(&singular));
    fs::remove_dir_all(path).unwrap();
}

#[test]
fn should_not_match_substring_inside_unrelated_word() {
    let path = directory();
    let base = KnowledgeBase::load(Some(path.clone())).unwrap();
    let mut unrelated = article();
    unrelated.id = "unrelated-note".into();
    unrelated.keywords = Vec::new();
    unrelated.text = "The workshop was refueled yesterday.".into();
    write_article(&path, &unrelated);
    base.refresh().unwrap();
    assert!(!base.search("fuel").unwrap().contains(&unrelated));
    fs::remove_dir_all(path).unwrap();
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
    write_article(&path, &keyworded);
    write_article(&path, &plain);
    base.refresh().unwrap();
    assert_eq!(base.search("timeline").unwrap(), vec![keyworded, plain]);
    fs::remove_dir_all(path).unwrap();
}

#[test]
fn should_preserve_other_articles_when_one_file_is_invalid() {
    let path = directory();
    let base = KnowledgeBase::load(Some(path.clone())).unwrap();
    write_article(&path, &article());
    fs::write(path.join("articles").join("bad.md"), "invalid").unwrap();
    assert_eq!(base.refresh().unwrap().len(), 1);
    assert_eq!(base.read("test-draft").unwrap(), article());
    fs::remove_dir_all(path).unwrap();
}

#[test]
fn should_parse_crlf_markdown() {
    let text = markdown(&article()).replace('\n', "\r\n");
    assert_eq!(
        Article::from_markdown(Path::new("test-draft.md"), &text).unwrap(),
        article()
    );
}

/// Fixed queries guard retrieval across bundled articles, including synonyms and inflections.
const RETRIEVAL_CASES: &[(&str, &str)] = &[
    ("zones", "zones-and-locations"),
    ("locations", "zones-and-locations"),
    ("what is a location", "zones-and-locations"),
    ("fuel", "fuel-and-magma-workshops"),
    ("magma workshop", "fuel-and-magma-workshops"),
    ("recipes requiring fuel", "fuel-and-magma-workshops"),
    (
        "what are fortress industries",
        "fortress-industries-overview",
    ),
    ("metalworking ore smelting forging", "metalworking-industry"),
    (
        "textile industry wool thread cloth clothing",
        "textile-industry",
    ),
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
        "can wild honey bees be installed in hives",
        "beekeeping-and-wild-colonies",
    ),
    ("empty hives bees colony", "beekeeping-and-wild-colonies"),
    (
        "which stones are magma safe",
        "stone-categories-flux-fuel-iron-magma-safe",
    ),
    (
        "sheriff appointment requirements",
        "justice-system-and-sheriff-appointment",
    ),
    (
        "nobody can forge weapons without a trained weaponsmith",
        "skills-labors-and-job-eligibility",
    ),
    (
        "find_candidates returns no smiths",
        "skills-labors-and-job-eligibility",
    ),
    (
        "can an unskilled dwarf learn a labor",
        "skills-labors-and-job-eligibility",
    ),
    (
        "who is good at smithing but not essential for farming",
        "skills-labors-and-job-eligibility",
    ),
    (
        "cave moss underground grass growth after cavern breach grazing pasture",
        "underground-grazing-and-pasture-safety",
    ),
    (
        "does walling off a cavern prevent moss growing in a mined pasture",
        "underground-grazing-and-pasture-safety",
    ),
    (
        "armor size race of smith small medium large helms dwarves wear",
        "armor-clothing-sizing-and-production",
    ),
    (
        "can a human make dwarf sized clothing and armor",
        "armor-clothing-sizing-and-production",
    ),
    (
        "minimum number of dwarves to create a militia squad",
        "militia-squads-eligibility-and-scheduling",
    ),
    (
        "can resident mercenaries join a squad and still do civilian work",
        "militia-squads-eligibility-and-scheduling",
    ),
    (
        "three seasons without migrants despite nearby civilization sites",
        "immigration-and-missing-migrant-waves",
    ),
    (
        "does creating wealth after the caravan leaves attract migrants next season",
        "immigration-and-missing-migrant-waves",
    ),
    ("sortable game time format", "game-time"),
    ("what are the dwarven month names", "game-time"),
    ("how is the fortress date reckoned", "game-time"),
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
