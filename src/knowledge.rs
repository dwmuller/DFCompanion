//! Fortress-independent reference articles and optional live Markdown content.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
    sync::RwLock,
};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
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
        "beekeeping-and-wild-colonies.md",
        include_str!("../kb/articles/beekeeping-and-wild-colonies.md"),
    ),
    (
        "production-flow-management.md",
        include_str!("../kb/articles/production-flow-management.md"),
    ),
    (
        "fortress-industries-overview.md",
        include_str!("../kb/articles/fortress-industries-overview.md"),
    ),
    (
        "metalworking-industry.md",
        include_str!("../kb/articles/metalworking-industry.md"),
    ),
    (
        "textile-industry.md",
        include_str!("../kb/articles/textile-industry.md"),
    ),
    (
        "stone-categories-flux-fuel-iron-magma-safe.md",
        include_str!("../kb/articles/stone-categories-flux-fuel-iron-magma-safe.md"),
    ),
    (
        "justice-system-and-sheriff-appointment.md",
        include_str!("../kb/articles/justice-system-and-sheriff-appointment.md"),
    ),
    (
        "skills-labors-and-job-eligibility.md",
        include_str!("../kb/articles/skills-labors-and-job-eligibility.md"),
    ),
    (
        "underground-grazing-and-pasture-safety.md",
        include_str!("../kb/articles/underground-grazing-and-pasture-safety.md"),
    ),
    (
        "armor-clothing-sizing-and-production.md",
        include_str!("../kb/articles/armor-clothing-sizing-and-production.md"),
    ),
    (
        "militia-squads-eligibility-and-scheduling.md",
        include_str!("../kb/articles/militia-squads-eligibility-and-scheduling.md"),
    ),
    (
        "immigration-and-missing-migrant-waves.md",
        include_str!("../kb/articles/immigration-and-missing-migrant-waves.md"),
    ),
];
const MAX_ARTICLE_BYTES: usize = 16 * 1024;
const MAX_TITLE_BYTES: usize = 128;
const MAX_ID_BYTES: usize = 80;
const MAX_REPORTED_CHANGES: usize = 16;
const MAX_KNOWLEDGE_BASELINE_BYTES: usize = 256 * 1024;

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

#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
pub struct ArticleChange {
    pub id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    pub change: &'static str,
    #[serde(skip)]
    pub version: Option<ArticleVersion>,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ArticleVersion {
    pub fingerprint: String,
}

pub type KnowledgeVersions = BTreeMap<String, ArticleVersion>;

fn article_version(article: &Article) -> ArticleVersion {
    let json = serde_json::to_vec(article).expect("article serialization cannot fail");
    let digest = Sha256::digest(json);
    ArticleVersion {
        fingerprint: format!("sha256-v1:{digest:x}"),
    }
}

pub fn versions(articles: &[Article]) -> KnowledgeVersions {
    articles
        .iter()
        .map(|article| (article.id.clone(), article_version(article)))
        .collect()
}

pub fn validate_versions(versions: &KnowledgeVersions) -> Result<(), String> {
    for (id, version) in versions {
        validate_id(id)?;
        let Some(digest) = version.fingerprint.strip_prefix("sha256-v1:") else {
            return Err(format!("Unsupported knowledge fingerprint for {id}."));
        };
        if digest.len() != 64 || !digest.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return Err(format!("Invalid knowledge fingerprint for {id}."));
        }
    }
    Ok(())
}

/// Coalesces changes while bounding the size of an automatic report.
#[derive(Clone, Debug, Default, Serialize, PartialEq, Eq)]
pub struct KnowledgeChanges {
    pub articles: BTreeMap<String, ArticleChange>,
    pub additional_changes_omitted: bool,
}

impl KnowledgeChanges {
    pub fn between(before: &[Article], after: &[Article]) -> Self {
        let before: BTreeMap<_, _> = before
            .iter()
            .map(|article| (&article.id, article))
            .collect();
        let after: BTreeMap<_, _> = after.iter().map(|article| (&article.id, article)).collect();
        let mut changes = Self::default();
        for id in before.keys().chain(after.keys()).collect::<BTreeSet<_>>() {
            let old = before.get(*id);
            let new = after.get(*id);
            let (article, change) = match (old, new) {
                (None, Some(article)) => (*article, "added"),
                (Some(article), None) => (*article, "removed"),
                (Some(old), Some(new)) if old != new => (*new, "updated"),
                _ => continue,
            };
            changes.insert(ArticleChange {
                id: article.id.clone(),
                title: Some(article.title.clone()),
                change,
                version: new.map(|article| article_version(article)),
            });
        }
        changes
    }

    fn insert(&mut self, change: ArticleChange) {
        if self.articles.contains_key(&change.id) || self.articles.len() < MAX_REPORTED_CHANGES {
            self.articles.insert(change.id.clone(), change);
        } else {
            self.additional_changes_omitted = true;
        }
    }

    pub fn merge(&mut self, other: Self) {
        for change in other.articles.into_values() {
            self.insert(change);
        }
        self.additional_changes_omitted |= other.additional_changes_omitted;
    }

    pub fn is_empty(&self) -> bool {
        self.articles.is_empty() && !self.additional_changes_omitted
    }

    /// Builds a bounded prefix so every change can be acknowledged separately.
    pub fn from_versions(
        before: &KnowledgeVersions,
        after: &KnowledgeVersions,
        articles: &[Article],
        limit: usize,
    ) -> Self {
        let mut changes = Self::default();
        for id in before.keys().chain(after.keys()).collect::<BTreeSet<_>>() {
            let old = before.get(id);
            let new = after.get(id);
            let change = match (old, new) {
                (None, Some(_)) => "added",
                (Some(_), None) => "removed",
                (Some(old), Some(new)) if old != new => "updated",
                _ => continue,
            };
            if changes.articles.len() == limit {
                break;
            }
            changes.insert(ArticleChange {
                id: id.clone(),
                title: articles
                    .iter()
                    .find(|article| article.id == *id)
                    .map(|article| article.title.clone()),
                change,
                version: new.cloned(),
            });
        }
        changes
    }

    pub fn apply_to(&self, versions: &mut KnowledgeVersions) {
        for change in self.articles.values() {
            if let Some(version) = &change.version {
                versions.insert(change.id.clone(), version.clone());
            } else {
                versions.remove(&change.id);
            }
        }
    }
}

#[derive(Deserialize)]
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
}

#[derive(Debug)]
pub struct KnowledgeBase {
    bundled: Vec<Article>,
    loaded: RwLock<LoadedArticles>,
    directory: Option<PathBuf>,
}

#[derive(Debug, Default)]
struct LoadedArticles {
    articles: BTreeMap<String, Article>,
    incomplete: bool,
}

impl KnowledgeBase {
    /// Loads bundled articles and, when enabled, the base's articles directory.
    pub fn load(base: Option<PathBuf>) -> Result<Self, String> {
        let directory = base.map(|path| path.join("articles"));
        let bundled = BUNDLED
            .iter()
            .map(|(name, text)| Article::from_markdown(Path::new(name), text))
            .collect::<Result<Vec<_>, _>>()?;
        if let Some(path) = &directory {
            fs::create_dir_all(path).map_err(|error| {
                format!(
                    "Could not create knowledge directory {}: {error}",
                    path.display()
                )
            })?;
        }
        let base = Self {
            bundled,
            loaded: RwLock::new(LoadedArticles::default()),
            directory,
        };
        for error in base.refresh()? {
            tracing::warn!("{error}");
        }
        Ok(base)
    }

    pub fn live_loading_enabled(&self) -> bool {
        self.directory.is_some()
    }

    /// Reload valid disk articles, allowing them to override bundled articles.
    pub fn refresh(&self) -> Result<Vec<String>, String> {
        let Some(directory) = &self.directory else {
            return Ok(Vec::new());
        };
        let mut loaded = BTreeMap::new();
        let mut errors = Vec::new();
        let entries = match fs::read_dir(directory) {
            Ok(entries) => entries,
            Err(error) => {
                self.loaded
                    .write()
                    .map_err(|_| "Knowledge articles are unavailable.".to_owned())?
                    .incomplete = true;
                return Err(format!(
                    "Could not read knowledge directory {}: {error}",
                    directory.display()
                ));
            }
        };
        for entry in entries {
            let entry = match entry {
                Ok(entry) => entry,
                Err(error) => {
                    self.loaded
                        .write()
                        .map_err(|_| "Knowledge articles are unavailable.".to_owned())?
                        .incomplete = true;
                    return Err(format!("Could not read knowledge directory entry: {error}"));
                }
            };
            let path = entry.path();
            if path.extension().and_then(|s| s.to_str()) != Some("md") {
                continue;
            }
            let result = fs::read_to_string(&path)
                .map_err(|error| format!("Could not read {}: {error}", path.display()))
                .and_then(|text| {
                    Article::from_markdown(&path, &text)
                        .map_err(|error| format!("Invalid article {}: {error}", path.display()))
                });
            match result {
                Ok(article) if loaded.contains_key(&article.id) => {
                    errors.push(format!(
                        "Duplicate article ID {} in {}.",
                        article.id,
                        path.display()
                    ));
                }
                Ok(article) => {
                    loaded.insert(article.id.clone(), article);
                }
                Err(error) => errors.push(error),
            }
        }
        let mut current = self
            .loaded
            .write()
            .map_err(|_| "Knowledge articles are unavailable.".to_owned())?;
        *current = LoadedArticles {
            articles: loaded,
            incomplete: !errors.is_empty(),
        };
        Ok(errors)
    }

    pub fn articles(&self) -> Result<Vec<Article>, String> {
        let loaded = self
            .loaded
            .read()
            .map_err(|_| "Knowledge articles are unavailable.".to_owned())?;
        Ok(self.effective_articles(&loaded.articles))
    }

    /// Incomplete disk reads must not be interpreted as article removals.
    pub fn versions(&self) -> Result<KnowledgeVersions, String> {
        self.versioned_articles().map(|(versions, _)| versions)
    }

    /// Returns versions and titles from the same complete library snapshot.
    pub fn versioned_articles(&self) -> Result<(KnowledgeVersions, Vec<Article>), String> {
        let loaded = self
            .loaded
            .read()
            .map_err(|_| "Knowledge articles are unavailable.".to_owned())?;
        if loaded.incomplete {
            return Err("Knowledge articles are incomplete; version tracking will retry after the reported errors are fixed.".to_owned());
        }
        let articles = self.effective_articles(&loaded.articles);
        let versions = versions(&articles);
        if serde_json::to_vec(&versions)
            .expect("knowledge versions are serializable")
            .len()
            > MAX_KNOWLEDGE_BASELINE_BYTES
        {
            return Err(format!(
                "Knowledge baseline exceeds the {MAX_KNOWLEDGE_BASELINE_BYTES}-byte limit."
            ));
        }
        Ok((versions, articles))
    }

    fn effective_articles(&self, loaded: &BTreeMap<String, Article>) -> Vec<Article> {
        self.bundled
            .iter()
            .map(|article| loaded.get(&article.id).unwrap_or(article))
            .chain(
                loaded
                    .values()
                    .filter(|article| !self.bundled.iter().any(|a| a.id == article.id)),
            )
            .cloned()
            .collect()
    }

    pub fn read(&self, id: &str) -> Result<Article, String> {
        self.articles()?
            .into_iter()
            .find(|article| article.id == id)
            .ok_or_else(|| format!("Knowledge article {id} was not found."))
    }

    pub fn search(&self, query: &str) -> Result<Vec<Article>, String> {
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
        let mut matches: Vec<_> = self
            .articles()?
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
