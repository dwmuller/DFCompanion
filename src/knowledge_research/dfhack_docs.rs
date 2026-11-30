//! Search and read only DFHack's stable documentation, without executing site JavaScript.

use std::collections::{BTreeMap, BTreeSet};

use scraper::{Html, Selector};
use serde::Deserialize;
use serde_json::{json, Value};
use snowstem::{Algorithm, Stemmer};
use url::Url;

const MAX_RESPONSE: usize = 2 * 1024 * 1024;
const READ_CHARACTERS: usize = 16_000;
const SEARCH_RESULTS: usize = 10;

pub(super) struct DfhackDocs {
    base: Url,
    index: Option<SearchIndex>,
}

#[derive(Deserialize)]
struct SearchIndex {
    docnames: Vec<String>,
    titles: Vec<String>,
    terms: BTreeMap<String, Posting>,
    titleterms: BTreeMap<String, Posting>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Posting {
    One(usize),
    Many(Vec<usize>),
}

impl Posting {
    fn documents(&self) -> &[usize] {
        match self {
            Self::One(id) => std::slice::from_ref(id),
            Self::Many(ids) => ids,
        }
    }
}

impl DfhackDocs {
    // The base is a build-time constant; tests substitute a loopback server.
    pub(super) fn new(base: &str) -> Result<Self, String> {
        Ok(Self {
            base: Url::parse(base).map_err(|error| format!("Invalid DFHack docs base: {error}"))?,
            index: None,
        })
    }

    pub(super) async fn search(
        &mut self,
        client: &reqwest::Client,
        query: &str,
        offset: usize,
    ) -> Result<Value, String> {
        if query.trim().is_empty() || query.len() > 1024 {
            return Err("DFHack documentation search must contain 1 to 1024 bytes.".to_owned());
        }
        let stemmer = Stemmer::create(Algorithm::English);
        let terms: BTreeSet<_> = query
            .split(|c: char| !c.is_alphanumeric())
            .filter(|term| !term.is_empty())
            .map(str::to_lowercase)
            .collect();
        if terms.is_empty() {
            return Err("Enter at least one DFHack documentation search term.".to_owned());
        }
        let index = match &self.index {
            Some(index) => index,
            None => {
                let url = self
                    .base
                    .join("searchindex.js")
                    .map_err(|error| error.to_string())?;
                let text = super::web_text(client, url, MAX_RESPONSE).await?;
                let json = text
                    .trim()
                    .trim_end_matches(';')
                    .strip_prefix("Search.setIndex(")
                    .and_then(|text| text.strip_suffix(')'))
                    .ok_or("DFHack documentation search index has an unexpected format.")?;
                let index: SearchIndex = serde_json::from_str(json).map_err(|error| {
                    format!("Invalid DFHack documentation search index: {error}")
                })?;
                if index.docnames.len() != index.titles.len()
                    || index
                        .terms
                        .values()
                        .chain(index.titleterms.values())
                        .flat_map(Posting::documents)
                        .any(|&id| id >= index.docnames.len())
                {
                    return Err(
                        "DFHack documentation search index has invalid document IDs.".to_owned(),
                    );
                }
                for name in &index.docnames {
                    documentation_url(&self.base, &format!("{name}.html"))?;
                }
                self.index.insert(index)
            }
        };
        let mut scores = vec![0; index.docnames.len()];
        let mut matches = vec![0; index.docnames.len()];
        for term in &terms {
            let stem = stemmer.stem(term);
            let variants: BTreeSet<&str> = [term.as_str(), stem.as_ref()].into_iter().collect();
            let mut term_scores = vec![0; scores.len()];
            for variant in variants {
                for (postings, score) in [(&index.terms, 1), (&index.titleterms, 4)] {
                    if let Some(posting) = postings.get(variant) {
                        for &id in posting.documents() {
                            term_scores[id] = term_scores[id].max(score);
                        }
                    }
                }
            }
            for (id, score) in term_scores.into_iter().enumerate() {
                scores[id] += score;
                matches[id] += usize::from(score > 0);
            }
        }
        let mut ids: Vec<_> = (0..scores.len())
            .filter(|&id| matches[id] == terms.len())
            .collect();
        ids.sort_by(|&a, &b| {
            scores[b]
                .cmp(&scores[a])
                .then_with(|| index.docnames[a].cmp(&index.docnames[b]))
        });
        if offset > ids.len() {
            return Err("DFHack documentation search offset is past the results.".to_owned());
        }
        let results: Result<Vec<_>, String> = ids
            .iter()
            .skip(offset)
            .take(SEARCH_RESULTS)
            .map(|&id| {
                let path = format!("{}.html", index.docnames[id]);
                let url = documentation_url(&self.base, &path)?;
                Ok(json!({"title": index.titles[id], "path": path, "url": url.as_str()}))
            })
            .collect();
        let next = offset.saturating_add(SEARCH_RESULTS);
        Ok(json!({"results": results?, "next_offset": (next < ids.len()).then_some(next)}))
    }

    pub(super) async fn read(
        &self,
        client: &reqwest::Client,
        path: &str,
        offset: usize,
    ) -> Result<Value, String> {
        let url = documentation_url(&self.base, path)?;
        let html = super::web_text(client, url.clone(), MAX_RESPONSE).await?;
        let document = Html::parse_document(&html);
        let title_selector = Selector::parse("title").expect("static selector");
        let body_selector = Selector::parse("div.body[role=main]").expect("static selector");
        let title = document
            .select(&title_selector)
            .next()
            .ok_or("DFHack documentation page has no title.")?
            .text()
            .collect::<String>();
        let body = document
            .select(&body_selector)
            .next()
            .ok_or("DFHack documentation page has no main content.")?;
        let mut text = String::new();
        for node in body.descendants() {
            if let Some(element) = node.value().as_element() {
                if matches!(
                    element.name(),
                    "div"
                        | "p"
                        | "pre"
                        | "h1"
                        | "h2"
                        | "h3"
                        | "h4"
                        | "h5"
                        | "h6"
                        | "li"
                        | "tr"
                        | "dt"
                        | "dd"
                        | "br"
                ) {
                    text.push('\n');
                }
            }
            if let Some(value) = node.value().as_text() {
                let hidden = node.ancestors().any(|ancestor| {
                    ancestor
                        .value()
                        .as_element()
                        .is_some_and(|element| matches!(element.name(), "script" | "style"))
                });
                if !hidden {
                    text.push_str(value);
                }
            }
        }
        let text = text
            .lines()
            .map(str::trim_end)
            .filter(|line| !line.trim().is_empty())
            .collect::<Vec<_>>()
            .join("\n");
        let text = text.trim();
        let total = text.chars().count();
        if total == 0 || offset >= total {
            return Err("DFHack documentation read offset is past the page content.".to_owned());
        }
        let chunk: String = text.chars().skip(offset).take(READ_CHARACTERS).collect();
        let next = offset.saturating_add(READ_CHARACTERS);
        Ok(json!({"title": title, "url": url.as_str(), "text": chunk,
            "next_offset": (next < total).then_some(next)}))
    }
}

// Accept relative HTML page paths only, so neither the model nor the index can escape the base.
fn documentation_url(base: &Url, path: &str) -> Result<Url, String> {
    if path.len() > 1024
        || !path.ends_with(".html")
        || path.split('/').any(|segment| {
            segment.is_empty()
                || segment.trim() != segment
                || segment == "."
                || segment == ".."
                || !segment
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"-_. ".contains(&c))
        })
    {
        return Err("Use a relative DFHack stable documentation page path, such as docs/tools/autolabor.html; URLs, traversal and query strings are not allowed.".to_owned());
    }
    base.join(path)
        .map_err(|error| format!("Invalid DFHack documentation path: {error}"))
}

#[cfg(test)]
mod tests;
