//! Fortress-independent reference articles and optional Markdown research content.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::Write,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, RwLock},
};

use serde::{Deserialize, Serialize};
use snowstem::{Algorithm, Stemmer};

const BUNDLED: &[(&str, &str)] = &[
    (
        "zones-and-locations.md",
        include_str!("../kb/articles/zones-and-locations.md"),
    ),
    (
        "fuel-and-magma-workshops.md",
        include_str!("../kb/articles/fuel-and-magma-workshops.md"),
    ),
    (
        "death-announcements.md",
        include_str!("../kb/articles/death-announcements.md"),
    ),
    (
        "farm-plot-yields-and-crop-mechanics.md",
        include_str!("../kb/articles/farm-plot-yields-and-crop-mechanics.md"),
    ),
    (
        "trade-depot-wagon-access-and-pathing.md",
        include_str!("../kb/articles/trade-depot-wagon-access-and-pathing.md"),
    ),
    (
        "noise-and-sleep.md",
        include_str!("../kb/articles/noise-and-sleep.md"),
    ),
    (
        "miasma-propagation-and-control.md",
        include_str!("../kb/articles/miasma-propagation-and-control.md"),
    ),
    (
        "manager-work-order-mechanics.md",
        include_str!("../kb/articles/manager-work-order-mechanics.md"),
    ),
    (
        "workshop-stockpile-input-output-links.md",
        include_str!("../kb/articles/workshop-stockpile-input-output-links.md"),
    ),
    (
        "fish-preparation-and-cooking.md",
        include_str!("../kb/articles/fish-preparation-and-cooking.md"),
    ),
    (
        "production-flow-management.md",
        include_str!("../kb/articles/production-flow-management.md"),
    ),
    (
        "stone-categories-flux-fuel-iron-magma-safe.md",
        include_str!("../kb/articles/stone-categories-flux-fuel-iron-magma-safe.md"),
    ),
    (
        "justice-system-and-sheriff-appointment.md",
        include_str!("../kb/articles/justice-system-and-sheriff-appointment.md"),
    ),
    // END BUNDLED ARTICLES - used by tools/promote-kb-article.ps1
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
    /// Extra search terms, such as synonyms or inflections the title and
    /// body do not already contain. Scored like the title; not shown as
    /// article content.
    #[serde(default)]
    pub keywords: Vec<String>,
    pub text: String,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Metadata {
    title: String,
    #[serde(default)]
    sources: Vec<String>,
    #[serde(default)]
    keywords: Vec<String>,
}

impl Article {
    /// Reads TOML metadata and Markdown body, deriving the ID from the filename stem.
    pub fn from_markdown(path: &Path, input: &str) -> Result<Self, String> {
        let id = article_id(path)?;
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
            id,
            title: metadata.title,
            sources: metadata.sources,
            keywords: metadata.keywords,
            text: text.trim().to_owned(),
        };
        validate(&article)?;
        Ok(article)
    }

    pub fn to_markdown(&self) -> Result<String, String> {
        validate(self)?;
        let metadata = Metadata {
            title: self.title.clone(),
            sources: self.sources.clone(),
            keywords: self.keywords.clone(),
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
    reservations: BTreeMap<String, Arc<()>>,
}

#[derive(Debug)]
pub struct KnowledgeBase {
    bundled: Vec<Article>,
    drafts: RwLock<Drafts>,
    persistence: Mutex<()>,
    directory: Option<PathBuf>,
    articles_directory: Option<PathBuf>,
}

impl KnowledgeBase {
    /// Enables research with separate drafts, unbundled articles, and suggestions.
    pub fn load_for_research(base: Option<PathBuf>) -> Result<Self, String> {
        let Some(base) = base else {
            return Self::load(None);
        };
        let suggestions = base.join("tool-suggestions");
        fs::create_dir_all(&suggestions).map_err(|error| {
            format!(
                "Could not create tool-suggestions directory {}: {error}",
                suggestions.display()
            )
        })?;
        Self::load_directories(Some(base.join("drafts")), Some(base.join("articles")))
    }

    pub fn load(directory: Option<PathBuf>) -> Result<Self, String> {
        Self::load_directories(directory, None)
    }

    fn load_directories(
        directory: Option<PathBuf>,
        articles_directory: Option<PathBuf>,
    ) -> Result<Self, String> {
        let bundled = BUNDLED
            .iter()
            .map(|(name, text)| Article::from_markdown(Path::new(name), text))
            .collect::<Result<Vec<_>, _>>()?;
        for path in directory.iter().chain(articles_directory.iter()) {
            fs::create_dir_all(path).map_err(|error| {
                format!(
                    "Could not create knowledge directory {}: {error}",
                    path.display()
                )
            })?;
        }
        let base = Self {
            bundled,
            drafts: RwLock::new(Drafts::default()),
            persistence: Mutex::new(()),
            directory,
            articles_directory,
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

    /// Reload valid drafts and unbundled articles together; bundled files never override the binary.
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
        for directory in [Some(directory), self.articles_directory.as_ref()]
            .into_iter()
            .flatten()
        {
            let entries = fs::read_dir(directory).map_err(|error| {
                format!(
                    "Could not read knowledge directory {}: {error}",
                    directory.display()
                )
            })?;
            for entry in entries {
                let entry = entry.map_err(|error| {
                    format!("Could not read knowledge directory entry: {error}")
                })?;
                let path = entry.path();
                if path.extension().and_then(|s| s.to_str()) != Some("md") {
                    continue;
                }
                if self.articles_directory.as_ref() == Some(directory)
                    && self.bundled.iter().any(|article| {
                        path.file_stem().and_then(|name| name.to_str()) == Some(article.id.as_str())
                    })
                {
                    continue;
                }
                let result = fs::read_to_string(&path)
                    .map_err(|error| format!("Could not read {}: {error}", path.display()))
                    .and_then(|text| {
                        Article::from_markdown(&path, &text)
                            .map_err(|error| format!("Invalid article {}: {error}", path.display()))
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
        }
        let mut drafts = self
            .drafts
            .write()
            .map_err(|_| "Knowledge articles are unavailable.".to_owned())?;
        let Drafts {
            loaded: previous,
            reservations,
            ..
        } = &mut *drafts;
        reservations.retain(|id, _| !loaded.contains_key(id) && !previous.contains_key(id));
        drafts.loaded = loaded;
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
        let stemmer = Stemmer::create(Algorithm::English);
        let terms: BTreeSet<_> = tokenize(query)
            .map(|term| normalize_term(&stemmer, term))
            .collect();
        if terms.is_empty() {
            return Err("Enter at least one search term.".to_owned());
        }
        let mut articles = self.articles()?;
        articles.extend_from_slice(staged);
        let mut matches: Vec<_> = articles
            .into_iter()
            .filter_map(|article| {
                let title_tokens: BTreeSet<_> = tokenize(&article.title)
                    .map(|term| normalize_term(&stemmer, term))
                    .collect();
                let id_tokens: BTreeSet<_> = tokenize(&article.id)
                    .map(|term| normalize_term(&stemmer, term))
                    .collect();
                let keyword_tokens: BTreeSet<_> = article
                    .keywords
                    .iter()
                    .flat_map(|keyword| tokenize(keyword))
                    .map(|term| normalize_term(&stemmer, term))
                    .collect();
                let text_tokens: BTreeSet<_> = tokenize(&article.text)
                    .map(|term| normalize_term(&stemmer, term))
                    .collect();
                let score: usize = terms
                    .iter()
                    .map(|term| {
                        usize::from(title_tokens.contains(term)) * 3
                            + usize::from(id_tokens.contains(term)) * 3
                            + usize::from(keyword_tokens.contains(term)) * 3
                            + usize::from(text_tokens.contains(term))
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
        if self
            .drafts
            .read()
            .map_err(|_| "Knowledge articles are unavailable.")?
            .reservations
            .contains_key(&article.id)
        {
            return Err(format!(
                "Knowledge article {} is reserved by a researcher.",
                article.id
            ));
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
                || drafts.reservations.contains_key(&article.id)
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

    pub fn research_drafts(self: &Arc<Self>) -> ResearchDrafts {
        ResearchDrafts {
            knowledge: self.clone(),
            owner: Arc::new(()),
        }
    }
}

/// Job-owned reservations. Dropping a job releases its unused IDs, including on cancellation.
pub struct ResearchDrafts {
    knowledge: Arc<KnowledgeBase>,
    owner: Arc<()>,
}

impl ResearchDrafts {
    pub fn reserve(&self, id: &str) -> Result<(), String> {
        validate_id(id)?;
        let base = &self.knowledge;
        let directory = base
            .directory
            .as_ref()
            .ok_or("Knowledge drafts are disabled.")?;
        let mut drafts = base
            .drafts
            .write()
            .map_err(|_| "Knowledge articles are unavailable.")?;
        if base.bundled.iter().any(|a| a.id == id)
            || drafts.loaded.contains_key(id)
            || drafts.pending.contains_key(id)
        {
            return Err(format!(
                "Knowledge article {id} already exists; read it before choosing another ID."
            ));
        }
        if let Some(owner) = drafts.reservations.get(id) {
            return if Arc::ptr_eq(owner, &self.owner) {
                Ok(())
            } else {
                Err(format!(
                    "Knowledge article {id} is reserved by another researcher."
                ))
            };
        }
        for directory in [Some(directory), base.articles_directory.as_ref()]
            .into_iter()
            .flatten()
        {
            let path = directory.join(format!("{id}.md"));
            if path
                .try_exists()
                .map_err(|error| format!("Could not check {}: {error}", path.display()))?
            {
                return Err(format!(
                    "Knowledge article file {} already exists.",
                    path.display()
                ));
            }
        }
        drafts
            .reservations
            .insert(id.to_owned(), self.owner.clone());
        Ok(())
    }

    /// Saves only this job's reserved IDs, never overwriting an existing file.
    pub fn save(&self, article: Article) -> Result<PathBuf, String> {
        let base = &self.knowledge;
        let directory = base
            .directory
            .as_ref()
            .ok_or("Knowledge drafts are disabled.")?;
        let _guard = base
            .persistence
            .lock()
            .map_err(|_| "Knowledge article persistence is unavailable.")?;
        let mut drafts = base
            .drafts
            .write()
            .map_err(|_| "Knowledge articles are unavailable.")?;
        if !drafts
            .reservations
            .get(&article.id)
            .is_some_and(|owner| Arc::ptr_eq(owner, &self.owner))
        {
            return Err(format!(
                "Knowledge article {} was not reserved by this researcher.",
                article.id
            ));
        }
        let path = directory.join(format!("{}.md", article.id));
        let result = validate(&article).and_then(|()| {
            if base.bundled.iter().any(|a| a.id == article.id)
                || drafts.loaded.contains_key(&article.id)
                || drafts.pending.contains_key(&article.id)
            {
                return Err(format!("Knowledge article {} already exists.", article.id));
            }
            if let Some(directory) = &base.articles_directory {
                let promoted = directory.join(format!("{}.md", article.id));
                if promoted
                    .try_exists()
                    .map_err(|error| format!("Could not check {}: {error}", promoted.display()))?
                {
                    return Err(format!(
                        "Knowledge article file {} already exists.",
                        promoted.display()
                    ));
                }
            }
            write_new_article(&path, &article)
        });
        if let Err(error) = result {
            drafts.reservations.remove(&article.id);
            return Err(error);
        }
        drafts.loaded.insert(article.id.clone(), article);
        Ok(path)
    }
}

impl Drop for ResearchDrafts {
    fn drop(&mut self) {
        match self.knowledge.drafts.write() {
            Ok(mut drafts) => {
                let Drafts {
                    loaded,
                    reservations,
                    ..
                } = &mut *drafts;
                reservations.retain(|id, owner| {
                    !Arc::ptr_eq(owner, &self.owner) || loaded.contains_key(id)
                });
            }
            Err(error) => tracing::error!(%error, "Could not release researcher ID reservations"),
        }
    }
}

fn article_id(path: &Path) -> Result<String, String> {
    let id = path
        .file_stem()
        .and_then(|name| name.to_str())
        .ok_or_else(|| format!("Invalid article filename {}.", path.display()))?;
    validate_id(id)?;
    Ok(id.to_owned())
}

/// Splits text into lowercase alphanumeric word tokens, matching word
/// boundaries rather than substrings (so a query for "fuel" does not match
/// inside "refueled").
fn tokenize(text: &str) -> impl Iterator<Item = String> + '_ {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|s| !s.is_empty())
        .map(str::to_lowercase)
}

/// Stems a lowercase token with the English Snowball algorithm, except for
/// numeric and id-like tokens (any token containing a digit), which are
/// left unchanged so version numbers and article IDs are never mangled.
fn normalize_term(stemmer: &Stemmer, term: String) -> String {
    if term.bytes().any(|b| b.is_ascii_digit()) {
        term
    } else {
        stemmer.stem(&term).into_owned()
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
    validate_id(&article.id)?;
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
    if article.keywords.len() > 32
        || article
            .keywords
            .iter()
            .any(|keyword| keyword.trim().is_empty() || keyword.len() > 128)
    {
        return Err(
            "Article keywords must be nonempty and at most 128 bytes each (maximum 32).".to_owned(),
        );
    }
    Ok(())
}

fn validate_id(id: &str) -> Result<(), String> {
    if id.is_empty()
        || id.len() > MAX_ID_BYTES
        || !id
            .bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
    {
        return Err("Article ID must contain only lowercase ASCII letters, digits and hyphens (maximum 80 bytes).".to_owned());
    }
    Ok(())
}

#[cfg(test)]
mod tests;
