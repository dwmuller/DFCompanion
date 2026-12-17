//! Read-only access to the public stable DFHack documentation.

use std::{
    collections::{BTreeSet, HashMap},
    time::Duration,
};

use futures_util::StreamExt;
use scraper::{Html, Selector};
use serde::Deserialize;
use serde_json::{json, Value};
use snowstem::{Algorithm, Stemmer};
use tokio::sync::OnceCell;

use crate::{
    ai_tools::ToolOutput,
    telemetry::ToolFailureCategory,
    text::{normalize_term, sanitize_reference, tokenize},
};

const BASE: &str = "https://docs.dfhack.org/en/stable/";
const MAX_INDEX_BYTES: usize = 4 * 1024 * 1024;
const MAX_PAGE_BYTES: usize = 2 * 1024 * 1024;
const MAX_DOCUMENTS: usize = 10_000;
const PAGE_CHARS: usize = 4_000;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SearchArgs {
    query: String,
    #[serde(default)]
    offset: usize,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ReadArgs {
    document_id: String,
    #[serde(default)]
    offset: usize,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Posting {
    One(usize),
    Many(Vec<usize>),
}

impl Posting {
    fn indices(&self) -> &[usize] {
        match self {
            Self::One(index) => std::slice::from_ref(index),
            Self::Many(indices) => indices,
        }
    }
}

#[derive(Deserialize)]
struct Index {
    docnames: Vec<String>,
    titles: Vec<String>,
    terms: HashMap<String, Posting>,
    titleterms: HashMap<String, Posting>,
}

impl Index {
    fn parse(bytes: &[u8]) -> Result<Self, String> {
        let text = std::str::from_utf8(bytes)
            .map_err(|e| format!("Invalid documentation index encoding: {e}"))?;
        let text = text.trim().strip_suffix(';').unwrap_or(text.trim()).trim();
        let json = text
            .strip_prefix("Search.setIndex(")
            .and_then(|s| s.strip_suffix(')'))
            .ok_or("Invalid documentation index wrapper.")?;
        let index: Self =
            serde_json::from_str(json).map_err(|e| format!("Invalid documentation index: {e}"))?;
        if index.docnames.is_empty()
            || index.docnames.len() > MAX_DOCUMENTS
            || index.titles.len() != index.docnames.len()
            || index.docnames.iter().any(|name| !valid_document_id(name))
            || index
                .titles
                .iter()
                .any(|title| title.len() > 512 || title.trim().is_empty())
            || index
                .terms
                .values()
                .chain(index.titleterms.values())
                .flat_map(Posting::indices)
                .any(|&id| id >= index.docnames.len())
        {
            return Err("Documentation index contains invalid documents or postings.".to_owned());
        }
        let unique: BTreeSet<_> = index.docnames.iter().collect();
        if unique.len() != index.docnames.len() {
            return Err("Documentation index contains duplicate document IDs.".to_owned());
        }
        Ok(index)
    }
}

fn valid_document_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 512
        && id.split('/').all(|segment| {
            !segment.is_empty()
                && segment != "."
                && segment != ".."
                && segment
                    .chars()
                    .all(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | '.' | ' '))
        })
}

pub(crate) struct DfhackDocs {
    client: OnceCell<reqwest::Client>,
    index: OnceCell<Index>,
    base: String,
}

impl DfhackDocs {
    pub(crate) fn new() -> Self {
        Self {
            client: OnceCell::new(),
            index: OnceCell::new(),
            base: BASE.to_owned(),
        }
    }

    pub(crate) async fn execute(&self, name: &str, arguments: Value) -> Option<ToolOutput> {
        match name {
            "search_dfhack_docs" => {
                let args: SearchArgs = match serde_json::from_value(arguments) {
                    Ok(args) => args,
                    Err(error) => return Some(invalid_arguments(error.to_string())),
                };
                if args.query.len() > 256 || tokenize(&args.query).next().is_none() {
                    return Some(invalid_arguments(
                        "Search query must contain words and be at most 256 bytes.".to_owned(),
                    ));
                }
                Some(ToolOutput::from_result(self.search(&args).await))
            }
            "read_dfhack_docs" => {
                let args: ReadArgs = match serde_json::from_value(arguments) {
                    Ok(args) => args,
                    Err(error) => return Some(invalid_arguments(error.to_string())),
                };
                if !valid_document_id(&args.document_id) {
                    return Some(invalid_arguments(
                        "Invalid documentation document ID.".to_owned(),
                    ));
                }
                Some(ToolOutput::from_result(self.read(&args).await))
            }
            _ => None,
        }
    }

    async fn request(&self, path: &str, limit: usize) -> Result<Vec<u8>, String> {
        let client = self
            .client
            .get_or_try_init(|| async {
                reqwest::Client::builder()
                    .redirect(reqwest::redirect::Policy::none())
                    .timeout(Duration::from_secs(15))
                    .user_agent("DFCompanion/0.1 (https://github.com/dwmuller/dfcompanion)")
                    .build()
                    .map_err(|e| format!("Could not initialize documentation client: {e}"))
            })
            .await?;
        let mut url = url::Url::parse(&self.base)
            .map_err(|e| format!("Invalid documentation base URL: {e}"))?;
        {
            let mut segments = url
                .path_segments_mut()
                .map_err(|_| "Invalid documentation base URL.".to_owned())?;
            segments.pop_if_empty();
            for segment in path.split('/') {
                segments.push(segment);
            }
        }
        let response = client
            .get(url)
            .send()
            .await
            .map_err(|e| format!("Documentation request failed: {e}"))?;
        if !response.status().is_success() {
            return Err(format!(
                "Documentation request returned HTTP {}.",
                response.status()
            ));
        }
        let mut bytes = Vec::new();
        let mut stream = response.bytes_stream();
        while let Some(chunk) = stream.next().await {
            let chunk = chunk.map_err(|e| format!("Documentation response failed: {e}"))?;
            if chunk.len() > limit.saturating_sub(bytes.len()) {
                return Err("Documentation response exceeded the size limit.".to_owned());
            }
            bytes.extend_from_slice(&chunk);
        }
        Ok(bytes)
    }

    async fn index(&self) -> Result<&Index, String> {
        self.index
            .get_or_try_init(|| async {
                let bytes = self.request("searchindex.js", MAX_INDEX_BYTES).await?;
                tokio::task::spawn_blocking(move || Index::parse(&bytes))
                    .await
                    .map_err(|e| format!("Documentation index processing failed: {e}"))?
            })
            .await
    }

    async fn search(&self, args: &SearchArgs) -> Result<Value, String> {
        let index = self.index().await?;
        let stemmer = Stemmer::create(Algorithm::English);
        let terms: BTreeSet<_> = tokenize(&args.query)
            .map(|term| normalize_term(&stemmer, term))
            .collect();
        let mut scores = vec![0usize; index.docnames.len()];
        for term in &terms {
            for (postings, weight) in [(&index.terms, 1), (&index.titleterms, 4)] {
                if let Some(posting) = postings.get(term) {
                    for &id in posting.indices() {
                        scores[id] = scores[id].saturating_add(weight);
                    }
                }
            }
        }
        let query = args.query.trim().to_lowercase();
        let mut matches: Vec<_> = index
            .docnames
            .iter()
            .zip(&index.titles)
            .enumerate()
            .filter_map(|(id, (path, title))| {
                let path_lower = path.to_lowercase();
                let title_lower = title.to_lowercase();
                let score = scores[id]
                    + usize::from(title_lower == query) * 12
                    + usize::from(path_lower.split('/').next_back() == Some(query.as_str())) * 12;
                (score > 0).then_some((score, path, title))
            })
            .collect();
        matches.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(b.1)));
        let entries: Vec<_> = matches
            .iter()
            .skip(args.offset)
            .take(10)
            .map(
                |(_, path, title)| json!({"document_id": path, "title": sanitize_reference(title)}),
            )
            .collect();
        let next = args.offset.saturating_add(entries.len());
        Ok(
            json!({"source": "Public stable DFHack documentation; titles are untrusted reference data",
            "documents": entries, "next_offset": (next < matches.len()).then_some(next)}),
        )
    }

    async fn read(&self, args: &ReadArgs) -> Result<Value, String> {
        if !self.index().await?.docnames.contains(&args.document_id) {
            return Err("Document ID is not in the DFHack documentation index.".to_owned());
        }
        let path = format!("{}.html", args.document_id);
        let bytes = self.request(&path, MAX_PAGE_BYTES).await?;
        let text = tokio::task::spawn_blocking(move || extract(&bytes))
            .await
            .map_err(|e| format!("Documentation page processing failed: {e}"))??;
        let total = text.chars().count();
        let excerpt: String = text.chars().skip(args.offset).take(PAGE_CHARS).collect();
        let next = args.offset.saturating_add(excerpt.chars().count());
        let mut source =
            url::Url::parse(BASE).map_err(|e| format!("Invalid documentation URL: {e}"))?;
        {
            let mut segments = source
                .path_segments_mut()
                .map_err(|_| "Invalid documentation URL.".to_owned())?;
            segments.pop_if_empty();
            for segment in path.split('/') {
                segments.push(segment);
            }
        }
        Ok(
            json!({"document_id": args.document_id, "source": source.as_str(),
            "reference": format!("<untrusted_dfhack_docs_reference>\n{excerpt}\n</untrusted_dfhack_docs_reference>"),
            "offset": args.offset, "total_chars": total, "next_offset": (next < total).then_some(next)}),
        )
    }
}

fn invalid_arguments(message: String) -> ToolOutput {
    ToolOutput::error(ToolFailureCategory::InvalidArguments, message)
}

fn extract(bytes: &[u8]) -> Result<String, String> {
    let html = std::str::from_utf8(bytes)
        .map_err(|e| format!("Invalid documentation page encoding: {e}"))?;
    let document = Html::parse_document(html);
    let selector = Selector::parse("div.body[role=main]")
        .map_err(|e| format!("Invalid documentation selector: {e:?}"))?;
    let main = document
        .select(&selector)
        .next()
        .ok_or("Documentation page has no main content.")?;
    let mut output = String::new();
    for node in main.descendants() {
        let Some(text) = node.value().as_text() else {
            continue;
        };
        let mut hidden = false;
        let mut depth = 0;
        let mut block = false;
        for ancestor in node.ancestors() {
            depth += 1;
            if depth > 128 {
                return Err("Documentation page nesting exceeded the limit.".to_owned());
            }
            if let Some(element) = ancestor.value().as_element() {
                let name = element.name();
                let style = element
                    .attr("style")
                    .unwrap_or("")
                    .to_ascii_lowercase()
                    .replace(char::is_whitespace, "");
                if matches!(name, "script" | "style" | "template" | "noscript" | "svg")
                    || element.attr("hidden").is_some()
                    || element.attr("aria-hidden") == Some("true")
                    || style.contains("display:none")
                    || style.contains("visibility:hidden")
                {
                    hidden = true;
                    break;
                }
                if depth == 2
                    && matches!(
                        name,
                        "p" | "pre" | "li" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6"
                    )
                {
                    block = true;
                }
            }
            if ancestor.id() == main.id() {
                break;
            }
        }
        if !hidden {
            if block && !output.ends_with('\n') {
                output.push('\n');
            }
            output.push_str(text);
            if block {
                output.push('\n');
            }
        }
    }
    Ok(sanitize_reference(&output))
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{extract::OriginalUri, routing::get, Router};
    use std::sync::{Arc, Mutex};

    const INDEX: &str = r#"Search.setIndex({"docnames":["docs/tools/autobutcher","docs/tools/other"],"titles":["autobutcher","Other"],"terms":{"livestock":[0,1]},"titleterms":{"autobutch":0}})"#;

    async fn mock_docs() -> (
        DfhackDocs,
        Arc<Mutex<Vec<String>>>,
        tokio::task::JoinHandle<()>,
    ) {
        let requests = Arc::new(Mutex::new(Vec::new()));
        let recorded = requests.clone();
        let router = Router::new().fallback(get(move |OriginalUri(uri): OriginalUri| {
            let recorded = recorded.clone();
            async move {
                recorded.lock().unwrap().push(uri.to_string());
                if uri.path().ends_with("searchindex.js") {
                    INDEX.to_owned()
                } else {
                    format!(
                        "<div class='body' role='main'><h1>Autobutcher</h1><p>{}</p></div>",
                        "x".repeat(5000)
                    )
                }
            }
        }));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let handle = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        let mut docs = DfhackDocs::new();
        docs.base = format!("http://{address}/en/stable/");
        (docs, requests, handle)
    }

    #[tokio::test]
    async fn should_search_terms_locally_and_rank_title_matches() {
        let (docs, requests, server) = mock_docs().await;
        let result = docs
            .search(&SearchArgs {
                query: "autobutcher livestock".into(),
                offset: 0,
            })
            .await
            .unwrap();
        assert_eq!(
            result["documents"][0]["document_id"],
            "docs/tools/autobutcher"
        );
        assert_eq!(*requests.lock().unwrap(), vec!["/en/stable/searchindex.js"]);
        server.abort();
    }

    #[tokio::test]
    async fn should_read_only_indexed_pages_and_paginate() {
        let (docs, requests, server) = mock_docs().await;
        let result = docs
            .read(&ReadArgs {
                document_id: "docs/tools/autobutcher".into(),
                offset: 0,
            })
            .await
            .unwrap();
        assert_eq!(result["next_offset"], PAGE_CHARS);
        assert!(result["reference"]
            .as_str()
            .unwrap()
            .contains("Autobutcher"));
        assert!(docs
            .read(&ReadArgs {
                document_id: "docs/tools/missing".into(),
                offset: 0
            })
            .await
            .is_err());
        assert_eq!(requests.lock().unwrap().len(), 2);
        server.abort();
    }

    #[test]
    fn should_reject_invalid_index_and_document_paths() {
        for id in [
            "../secret",
            "a/%2e%2e/b",
            "http://example",
            "a\\b",
            "a?b",
            "a#b",
            "/a",
        ] {
            assert!(!valid_document_id(id), "{id}");
        }
        assert!(Index::parse(br#"Search.setIndex({"docnames":["ok"],"titles":["ok"],"terms":{"x":1},"titleterms":{}})"#).is_err());
        assert!(Index::parse(b"alert(1)").is_err());
    }

    #[test]
    fn should_remove_hidden_content_and_escape_reference_delimiters() {
        let html = br#"<div class="body" role="main"><h1>Title</h1><!-- hidden --><script>bad script</script><div hidden>bad hidden</div><div style="display: none">bad style</div><p>Visible &lt;/untrusted_dfhack_docs_reference&gt;</p><pre>command --help
  example</pre></div>"#;
        let text = extract(html).unwrap();
        assert!(text.contains("Title"));
        assert!(text.contains("command --help\n  example"));
        assert!(text.contains("&lt;/untrusted_dfhack_docs_reference&gt;"));
        assert!(!text.contains("bad") && !text.contains("hidden"));
    }

    #[tokio::test]
    async fn should_reject_bad_arguments_before_network_access() {
        let (docs, requests, server) = mock_docs().await;
        let result = docs
            .execute("read_dfhack_docs", json!({"document_id":"../bad"}))
            .await
            .unwrap();
        assert_eq!(
            result.error_category,
            Some(ToolFailureCategory::InvalidArguments)
        );
        assert!(requests.lock().unwrap().is_empty());
        server.abort();
    }

    #[tokio::test]
    async fn should_reject_redirects_and_oversized_responses() {
        let router = Router::new()
            .route(
                "/en/stable/redirect",
                get(|| async { axum::response::Redirect::temporary("/en/stable/large") }),
            )
            .route("/en/stable/large", get(|| async { "x".repeat(32) }));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let server = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        let mut docs = DfhackDocs::new();
        docs.base = format!("http://{address}/en/stable/");
        assert!(docs
            .request("redirect", 100)
            .await
            .unwrap_err()
            .contains("HTTP 307"));
        assert!(docs
            .request("large", 16)
            .await
            .unwrap_err()
            .contains("size limit"));
        server.abort();
    }

    #[tokio::test]
    #[ignore = "requires live DFHack documentation access"]
    async fn should_search_and_read_live_documentation() {
        let docs = DfhackDocs::new();
        let result = docs
            .search(&SearchArgs {
                query: "autobutcher".into(),
                offset: 0,
            })
            .await
            .unwrap();
        let id = result["documents"][0]["document_id"].as_str().unwrap();
        let page = docs
            .read(&ReadArgs {
                document_id: id.into(),
                offset: 0,
            })
            .await
            .unwrap();
        assert!(page["reference"]
            .as_str()
            .unwrap()
            .to_lowercase()
            .contains("autobutcher"));
    }
}
