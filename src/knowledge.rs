//! Fortress-independent reference articles and optional Markdown drafts.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::Write,
    path::{Path, PathBuf},
    sync::{Mutex, RwLock},
};

use serde::{Deserialize, Serialize};

const BUNDLED: [&str; 3] = [
    include_str!("../kb/articles/zones.md"),
    include_str!("../kb/articles/fuel.md"),
    include_str!("../kb/articles/deaths.md"),
];
const MAX_ARTICLE_BYTES: usize = 16 * 1024;
const MAX_TITLE_BYTES: usize = 128;
const MAX_ID_BYTES: usize = 80;

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Article {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub sources: Vec<String>,
    pub text: String,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Metadata {
    id: String,
    title: String,
    #[serde(default)]
    sources: Vec<String>,
}

impl Article {
    pub fn from_markdown(input: &str) -> Result<Self, String> {
        let input = input
            .strip_prefix("+++\n")
            .or_else(|| input.strip_prefix("+++\r\n"))
            .ok_or("Article must begin with a +++ metadata header.")?;
        let (header, text) = input
            .split_once("\n+++\n")
            .or_else(|| input.split_once("\r\n+++\r\n"))
            .ok_or("Article metadata header is not terminated by +++.")?;
        let metadata: Metadata =
            toml::from_str(header).map_err(|error| format!("Invalid article metadata: {error}"))?;
        let article = Self {
            id: metadata.id,
            title: metadata.title,
            sources: metadata.sources,
            text: text.trim().to_owned(),
        };
        validate(&article)?;
        Ok(article)
    }

    pub fn to_markdown(&self) -> Result<String, String> {
        validate(self)?;
        let metadata = Metadata {
            id: self.id.clone(),
            title: self.title.clone(),
            sources: self.sources.clone(),
        };
        let header = toml::to_string(&metadata)
            .map_err(|error| format!("Could not encode article metadata: {error}"))?;
        Ok(format!("+++\n{header}+++\n\n{}\n", self.text.trim()))
    }
}

#[derive(Default, Debug)]
struct Drafts {
    loaded: BTreeMap<String, Article>,
    pending: BTreeMap<String, Article>,
}

#[derive(Debug)]
pub struct KnowledgeBase {
    bundled: Vec<Article>,
    drafts: RwLock<Drafts>,
    persistence: Mutex<()>,
    directory: Option<PathBuf>,
}

impl KnowledgeBase {
    pub fn load(directory: Option<PathBuf>) -> Result<Self, String> {
        let bundled = BUNDLED
            .iter()
            .map(|text| Article::from_markdown(text))
            .collect::<Result<Vec<_>, _>>()?;
        if let Some(path) = &directory {
            fs::create_dir_all(path).map_err(|error| {
                format!(
                    "Could not create draft directory {}: {error}",
                    path.display()
                )
            })?;
        }
        let base = Self {
            bundled,
            drafts: RwLock::new(Drafts::default()),
            persistence: Mutex::new(()),
            directory,
        };
        for error in base.refresh()? {
            tracing::warn!("{error}");
        }
        Ok(base)
    }

    pub fn editing_enabled(&self) -> bool {
        self.directory.is_some()
    }
    pub fn directory(&self) -> Option<&Path> {
        self.directory.as_deref()
    }
    pub fn bundled(&self) -> &[Article] {
        &self.bundled
    }

    /// Reload independently valid files; invalid files are reported without hiding other drafts.
    pub fn refresh(&self) -> Result<Vec<String>, String> {
        let Some(directory) = &self.directory else {
            return Ok(Vec::new());
        };
        let _guard = self
            .persistence
            .lock()
            .map_err(|_| "Knowledge article persistence is unavailable.".to_owned())?;
        let mut loaded = BTreeMap::new();
        let mut errors = Vec::new();
        let entries = fs::read_dir(directory).map_err(|error| {
            format!(
                "Could not read draft directory {}: {error}",
                directory.display()
            )
        })?;
        for entry in entries {
            let entry =
                entry.map_err(|error| format!("Could not read draft directory entry: {error}"))?;
            let path = entry.path();
            if path.extension().and_then(|s| s.to_str()) != Some("md") {
                continue;
            }
            let result = fs::read_to_string(&path)
                .map_err(|error| format!("Could not read {}: {error}", path.display()))
                .and_then(|text| {
                    Article::from_markdown(&text)
                        .map_err(|error| format!("Invalid draft {}: {error}", path.display()))
                });
            match result {
                Ok(article)
                    if self.bundled.iter().any(|a| a.id == article.id)
                        || loaded.contains_key(&article.id) =>
                {
                    errors.push(format!(
                        "Duplicate article ID {} in {}.",
                        article.id,
                        path.display()
                    ))
                }
                Ok(article) => {
                    loaded.insert(article.id.clone(), article);
                }
                Err(error) => errors.push(error),
            }
        }
        self.drafts
            .write()
            .map_err(|_| "Knowledge articles are unavailable.".to_owned())?
            .loaded = loaded;
        Ok(errors)
    }

    pub fn articles(&self) -> Result<Vec<Article>, String> {
        let drafts = self
            .drafts
            .read()
            .map_err(|_| "Knowledge articles are unavailable.".to_owned())?;
        Ok(self
            .bundled
            .iter()
            .chain(
                drafts
                    .loaded
                    .values()
                    .filter(|article| !drafts.pending.contains_key(&article.id)),
            )
            .chain(drafts.pending.values())
            .cloned()
            .collect())
    }

    pub fn candidates(&self) -> Result<Vec<Article>, String> {
        let drafts = self
            .drafts
            .read()
            .map_err(|_| "Knowledge articles are unavailable.".to_owned())?;
        Ok(drafts
            .loaded
            .values()
            .filter(|article| !drafts.pending.contains_key(&article.id))
            .chain(drafts.pending.values())
            .cloned()
            .collect())
    }

    pub fn read(&self, id: &str) -> Result<Article, String> {
        self.articles()?
            .into_iter()
            .find(|article| article.id == id)
            .ok_or_else(|| format!("Knowledge article {id} was not found."))
    }

    pub fn search(&self, query: &str) -> Result<Vec<Article>, String> {
        self.search_with_staged(query, &[])
    }

    pub fn search_with_staged(
        &self,
        query: &str,
        staged: &[Article],
    ) -> Result<Vec<Article>, String> {
        if query.len() > 1024 {
            return Err("Search query exceeds 1024 bytes.".to_owned());
        }
        let terms: Vec<_> = query
            .split(|c: char| !c.is_alphanumeric())
            .filter(|s| !s.is_empty())
            .map(str::to_lowercase)
            .collect();
        if terms.is_empty() {
            return Err("Enter at least one search term.".to_owned());
        }
        let mut articles = self.articles()?;
        articles.extend_from_slice(staged);
        let mut matches: Vec<_> = articles
            .into_iter()
            .filter_map(|article| {
                let title = article.title.to_lowercase();
                let text = article.text.to_lowercase();
                let id = article.id.to_lowercase();
                let score: usize = terms
                    .iter()
                    .map(|term| {
                        usize::from(title.contains(term)) * 3
                            + usize::from(id.contains(term)) * 3
                            + usize::from(text.contains(term))
                    })
                    .sum();
                (score > 0).then_some((score, article))
            })
            .collect();
        matches.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.id.cmp(&b.1.id)));
        Ok(matches.into_iter().map(|(_, article)| article).collect())
    }

    pub fn validate_candidate(&self, article: &Article, staged: &[Article]) -> Result<(), String> {
        validate(article)?;
        if self
            .articles()?
            .iter()
            .chain(staged)
            .any(|existing| existing.id == article.id)
        {
            return Err(format!("Knowledge article {} already exists.", article.id));
        }
        Ok(())
    }

    pub fn stage_candidates(&self, updates: &[Article], create_only: bool) -> Result<(), String> {
        if !self.editing_enabled() {
            return Err("Candidate article editing is disabled.".to_owned());
        }
        if !create_only {
            return Err("Edit draft files directly.".to_owned());
        }
        let mut drafts = self
            .drafts
            .write()
            .map_err(|_| "Knowledge articles are unavailable.".to_owned())?;
        let mut ids = BTreeSet::new();
        for article in updates {
            validate(article)?;
            if self.bundled.iter().any(|a| a.id == article.id)
                || drafts.loaded.contains_key(&article.id)
                || drafts.pending.contains_key(&article.id)
                || !ids.insert(&article.id)
            {
                return Err(format!("Knowledge article {} already exists.", article.id));
            }
        }
        for article in updates {
            drafts.pending.insert(article.id.clone(), article.clone());
        }
        Ok(())
    }

    pub fn persist_candidates(&self) -> Result<(), String> {
        self.persist_pending(None)
    }

    fn persist_pending(&self, only_id: Option<&str>) -> Result<(), String> {
        let directory = self
            .directory
            .as_ref()
            .ok_or("Candidate article editing is disabled.")?;
        let _guard = self
            .persistence
            .lock()
            .map_err(|_| "Knowledge article persistence is unavailable.".to_owned())?;
        let pending: Vec<_> = self
            .drafts
            .read()
            .map_err(|_| "Knowledge articles are unavailable.".to_owned())?
            .pending
            .values()
            .filter(|article| only_id.is_none_or(|id| article.id == id))
            .cloned()
            .collect();
        let mut errors = Vec::new();
        for article in pending {
            let path = directory.join(format!("{}.md", article.id));
            if let Err(error) = write_new_article(&path, &article) {
                errors.push(error);
                continue;
            }
            let mut drafts = self
                .drafts
                .write()
                .map_err(|_| "Knowledge articles are unavailable.".to_owned())?;
            drafts.pending.remove(&article.id);
            drafts.loaded.insert(article.id.clone(), article);
        }
        if errors.is_empty() {
            Ok(())
        } else {
            Err(errors.join("\n"))
        }
    }

    pub fn save_candidates(&self, updates: &[Article], create_only: bool) -> Result<(), String> {
        self.stage_candidates(updates, create_only)?;
        self.persist_candidates().map_err(|error| {
            format!("Changes remain available in memory but were not saved to disk: {error}")
        })
    }

    pub fn save_research_draft(&self, article: Article) -> Result<PathBuf, String> {
        self.stage_candidates(std::slice::from_ref(&article), true)?;
        self.persist_pending(Some(&article.id)).map_err(|error| {
            format!("Draft remains available in memory but was not saved to disk: {error}")
        })?;
        Ok(self
            .directory
            .as_ref()
            .expect("staging checked directory")
            .join(format!("{}.md", article.id)))
    }
}

fn write_new_article(path: &Path, article: &Article) -> Result<(), String> {
    let data = article.to_markdown()?;
    let temp = path.with_extension(format!("{}.tmp", rand::random::<u64>()));
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temp)
        .map_err(|error| {
            format!(
                "Could not create temporary draft {}: {error}",
                temp.display()
            )
        })?;
    let result = (|| {
        file.write_all(data.as_bytes())?;
        file.sync_all()?;
        drop(file);
        fs::hard_link(&temp, path)?;
        Ok::<(), std::io::Error>(())
    })();
    if let Err(error) = fs::remove_file(&temp) {
        tracing::warn!(path = %temp.display(), %error, "Could not remove temporary knowledge draft");
    }
    result.map_err(|error| format!("Could not create draft {}: {error}", path.display()))
}

fn validate(article: &Article) -> Result<(), String> {
    if article.id.is_empty()
        || article.id.len() > MAX_ID_BYTES
        || !article
            .id
            .bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
    {
        return Err("Article ID must contain only lowercase ASCII letters, digits and hyphens (maximum 80 bytes).".to_owned());
    }
    if article.title.trim().is_empty() || article.title.len() > MAX_TITLE_BYTES {
        return Err("Article title must be nonempty and at most 128 bytes.".to_owned());
    }
    if article.text.trim().is_empty() || article.text.len() > MAX_ARTICLE_BYTES {
        return Err("Article text must be nonempty and at most 16384 bytes.".to_owned());
    }
    if article.sources.len() > 32
        || article
            .sources
            .iter()
            .any(|source| source.trim().is_empty() || source.len() > 2048)
    {
        return Err(
            "Article sources must be nonempty and at most 2048 bytes each (maximum 32).".to_owned(),
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn article() -> Article {
        Article {
            id: "test-draft".into(),
            title: "Test draft".into(),
            sources: vec!["Source citation".into()],
            text: "Relevant mechanic".into(),
        }
    }

    fn directory() -> PathBuf {
        std::env::temp_dir().join(format!("dfcompanion-kb-{}", rand::random::<u64>()))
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
}
