use super::*;
use axum::{http::StatusCode, routing::get, Router};
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};

async fn serve(
    body: String,
    status: StatusCode,
) -> (String, Arc<AtomicUsize>, tokio::task::JoinHandle<()>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}/en/stable/", listener.local_addr().unwrap());
    let count = Arc::new(AtomicUsize::new(0));
    let requests = count.clone();
    let server = tokio::spawn(async move {
        axum::serve(
            listener,
            Router::new().fallback(get(move || {
                let body = body.clone();
                requests.fetch_add(1, Ordering::SeqCst);
                async move {
                    (
                        status,
                        [("location", "https://example.com/forbidden")],
                        body,
                    )
                }
            })),
        )
        .await
        .unwrap();
    });
    (base, count, server)
}

fn client() -> reqwest::Client {
    reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap()
}

#[test]
fn should_reject_paths_that_can_escape_stable_documentation() {
    let base = Url::parse(super::super::DFHACK_DOCS).unwrap();
    for path in [
        "https://example.com/page.html",
        "//example.com/page.html",
        "../latest/index.html",
        "/en/latest/index.html",
        "docs/../../../index.html",
        "docs/%2e%2e/index.html",
        "docs%2ftools/index.html",
        r"docs\tools\index.html",
        "index.html?redirect=evil",
        "index.html#section",
        "searchindex.js",
        "./index.html",
        "docs//index.html",
        " ../latest/index.html",
        "docs/.. /index.html",
    ] {
        assert!(documentation_url(&base, path).is_err(), "{path}");
    }
}

#[test]
fn should_encode_spaces_when_documentation_paths_include_them() {
    let base = Url::parse(super::super::DFHACK_DOCS).unwrap();
    assert_eq!(
        documentation_url(&base, "docs/dev/Lua API.html")
            .unwrap()
            .as_str(),
        "https://docs.dfhack.org/en/stable/docs/dev/Lua%20API.html"
    );
}

#[tokio::test]
async fn should_search_stemmed_terms_and_prioritize_titles_when_index_is_cached() {
    let index = json!({
        "docnames":["docs/tools/other","docs/tools/autolabor","docs/tools/autofarm"],
        "titles":["Other","autolabor","autofarm"],
        "terms":{"labor":[0,1],"enabl":[0,1,2]},
        "titleterms":{"labor":1}
    });
    let (base, count, server) = serve(format!("Search.setIndex({index});"), StatusCode::OK).await;
    let mut docs = DfhackDocs::new(&base).unwrap();
    for _ in 0..2 {
        let result = docs.search(&client(), "enabled labor", 0).await.unwrap();
        assert_eq!(
            result["results"]
                .as_array()
                .unwrap()
                .iter()
                .map(|r| r["path"].as_str().unwrap())
                .collect::<Vec<_>>(),
            vec!["docs/tools/autolabor.html", "docs/tools/other.html"]
        );
    }
    assert_eq!(count.load(Ordering::SeqCst), 1);
    server.abort();
}

#[tokio::test]
async fn should_paginate_search_results_when_more_than_ten_pages_match() {
    let index = json!({
        "docnames":(0..12).map(|i|format!("page{i:02}")).collect::<Vec<_>>(),
        "titles":(0..12).map(|i|format!("Page {i}")).collect::<Vec<_>>(),
        "terms":{"labor":(0..12).collect::<Vec<_>>()},
        "titleterms":{}
    });
    let (base, _, server) = serve(format!("Search.setIndex({index})"), StatusCode::OK).await;
    let mut docs = DfhackDocs::new(&base).unwrap();
    let first = docs.search(&client(), "labor", 0).await.unwrap();
    let second = docs
        .search(
            &client(),
            "labor",
            first["next_offset"].as_u64().unwrap() as usize,
        )
        .await
        .unwrap();
    assert_eq!(first["results"].as_array().unwrap().len(), 10);
    assert_eq!(second["results"].as_array().unwrap().len(), 2);
    assert!(second["next_offset"].is_null());
    server.abort();
}

#[tokio::test]
async fn should_read_only_main_content_when_page_contains_navigation_and_scripts() {
    let html = "<title>autolabor &amp; DFHack 53</title><nav>Navigation</nav><div class=\"body\" role=\"main\"><h1>Labor</h1><p>Use &lt;enable&gt; &amp; <strong>read</strong>.</p><script>hidden()</script><style>hidden{}</style></div><footer>Footer</footer>";
    let (base, _, server) = serve(html.to_owned(), StatusCode::OK).await;
    let result = DfhackDocs::new(&base)
        .unwrap()
        .read(&client(), "docs/tools/autolabor.html", 0)
        .await
        .unwrap();
    assert_eq!(result["title"], "autolabor & DFHack 53");
    assert_eq!(result["url"], format!("{base}docs/tools/autolabor.html"));
    assert_eq!(result["text"], "Labor\nUse <enable> & read.");
    assert!(result["next_offset"].is_null());
    server.abort();
}

#[tokio::test]
async fn should_paginate_unicode_content_without_losing_characters() {
    let text = "\u{e9}".repeat(READ_CHARACTERS + 1);
    let (base, _, server) = serve(
        format!("<title>Long</title><div class=\"body\" role=\"main\">{text}</div>"),
        StatusCode::OK,
    )
    .await;
    let docs = DfhackDocs::new(&base).unwrap();
    let first = docs.read(&client(), "index.html", 0).await.unwrap();
    let second = docs
        .read(
            &client(),
            "index.html",
            first["next_offset"].as_u64().unwrap() as usize,
        )
        .await
        .unwrap();
    assert_eq!(
        format!(
            "{}{}",
            first["text"].as_str().unwrap(),
            second["text"].as_str().unwrap()
        ),
        text
    );
    assert_eq!(
        first["text"].as_str().unwrap().chars().count(),
        READ_CHARACTERS
    );
    assert!(second["next_offset"].is_null());
    server.abort();
}

#[tokio::test]
async fn should_reject_redirects_instead_of_fetching_other_sites() {
    let (base, count, server) = serve(String::new(), StatusCode::FOUND).await;
    let error = DfhackDocs::new(&base)
        .unwrap()
        .read(&client(), "index.html", 0)
        .await
        .unwrap_err();
    assert!(error.contains("redirects are not allowed"));
    assert_eq!(count.load(Ordering::SeqCst), 1);
    server.abort();
}

#[tokio::test]
async fn should_report_oversized_or_invalid_responses_instead_of_returning_content() {
    for (body, expected) in [
        ("x".repeat(MAX_RESPONSE + 1), "exceeds the permitted size"),
        ("not an index".to_owned(), "unexpected format"),
        ("Search.setIndex({\"docnames\":[\"index\"],\"titles\":[\"Index\"],\"terms\":{\"bad\":1},\"titleterms\":{}})".to_owned(), "invalid document IDs"),
    ] {
        let (base, _, server) = serve(body, StatusCode::OK).await;
        let error = DfhackDocs::new(&base).unwrap().search(&client(), "labor", 0).await.unwrap_err();
        assert!(error.contains(expected), "{error}");
        server.abort();
    }
}

#[tokio::test]
async fn should_report_missing_pages_and_invalid_offsets_without_success_shaped_results() {
    let (base, _, server) = serve("Not found".into(), StatusCode::NOT_FOUND).await;
    assert!(DfhackDocs::new(&base)
        .unwrap()
        .read(&client(), "index.html", 0)
        .await
        .unwrap_err()
        .contains("404"));
    server.abort();
    let (base, _, server) = serve(
        "<title>Page</title><div class=\"body\" role=\"main\">text</div>".into(),
        StatusCode::OK,
    )
    .await;
    assert!(DfhackDocs::new(&base)
        .unwrap()
        .read(&client(), "index.html", 4)
        .await
        .unwrap_err()
        .contains("offset"));
    server.abort();
}

#[tokio::test]
#[ignore = "requires access to the public DFHack documentation site"]
async fn should_search_and_read_public_stable_documentation() {
    let mut docs = DfhackDocs::new(super::super::DFHACK_DOCS).unwrap();
    let result = docs.search(&client(), "autolabor", 0).await.unwrap();
    let page = result["results"]
        .as_array()
        .unwrap()
        .iter()
        .find(|page| page["path"] == "docs/tools/autolabor.html")
        .unwrap();
    let result = docs
        .read(&client(), page["path"].as_str().unwrap(), 0)
        .await
        .unwrap();
    assert!(result["title"].as_str().unwrap().contains("DFHack"));
    assert!(result["text"].as_str().unwrap().contains("enable"));
    assert_eq!(
        result["url"],
        "https://docs.dfhack.org/en/stable/docs/tools/autolabor.html"
    );
}
