use super::*;
use axum::{
    body::{to_bytes, Body},
    extract::State,
    http::Request,
    response::IntoResponse,
    routing::any,
    Json, Router,
};
use std::{collections::VecDeque, sync::Mutex};
use tokio::net::TcpListener;

#[tokio::test]
async fn should_not_emit_companion_telemetry_when_research_runs() {
    use tracing::instrument::WithSubscriber;
    use tracing_subscriber::prelude::*;
    let (address, server) = serve_script(vec![
        tool_call_response("tool_help", r#"{"name":"get_fortress_overview"}"#),
        final_response(r#"{"kb_articles":[],"tool_suggestions":[]}"#),
    ])
    .await;
    let drafts = drafts_directory();
    let knowledge = Arc::new(KnowledgeBase::load(Some(drafts.clone())).unwrap());
    let directory = drafts.parent().unwrap().join("telemetry");
    let (layer, guard) =
        crate::telemetry::start(&directory, Arc::new(|message| panic!("{message}"))).unwrap();
    let result = research_with_profile(
        &test_profile(address),
        "secret",
        knowledge,
        "problem",
        WIKI_API,
        DFHACK_DOCS,
    )
    .with_subscriber(tracing_subscriber::registry().with(layer))
    .await;
    drop(guard);
    server.abort();
    let text = std::fs::read_dir(directory)
        .unwrap()
        .map(|entry| std::fs::read_to_string(entry.unwrap().path()).unwrap())
        .collect::<String>();
    remove_test_root(&drafts);
    assert!(result.is_ok());
    assert!(text.is_empty());
}

#[tokio::test]
async fn should_stop_research_when_reported_cumulative_tokens_exceed_safety_budget() {
    let mut response = final_response(r#"{"kb_articles":[],"tool_suggestions":[]}"#);
    response["usage"] = json!({"prompt_tokens": MAX_RESEARCH_TOKENS, "completion_tokens": 1});
    let (address, server) = serve_script(vec![response]).await;
    let drafts = drafts_directory();
    let result = research_with_profile(
        &test_profile(address),
        "secret",
        Arc::new(KnowledgeBase::load(Some(drafts.clone())).unwrap()),
        "problem",
        WIKI_API,
        DFHACK_DOCS,
    )
    .await;
    server.abort();
    remove_test_root(&drafts);
    assert!(result
        .unwrap_err()
        .contains("cumulative token safety budget"));
}

#[tokio::test]
async fn should_stop_research_before_sending_input_larger_than_profile_context() {
    let (address, server) = serve_script(vec![]).await;
    let drafts = drafts_directory();
    let mut profile = test_profile(address);
    profile.context_window_tokens = 4097;
    profile.max_output_tokens = 1;
    let result = research_with_profile(
        &profile,
        "secret",
        Arc::new(KnowledgeBase::load(Some(drafts.clone())).unwrap()),
        &"problem ".repeat(8192),
        WIKI_API,
        DFHACK_DOCS,
    )
    .await;
    server.abort();
    remove_test_root(&drafts);
    assert!(result.unwrap_err().contains("input context budget"));
}

#[tokio::test]
async fn should_stop_research_when_provider_repeats_tool_requests_indefinitely() {
    let mut response = tool_call_response("unknown", "{}");
    response["usage"] = json!({"prompt_tokens": 0, "completion_tokens": 0});
    let (address, server) = serve_script(vec![response; MAX_RESEARCH_ROUNDS]).await;
    let drafts = drafts_directory();
    let mut profile = test_profile(address);
    profile.context_window_tokens = 1_000_000;
    let result = research_with_profile(
        &profile,
        "secret",
        Arc::new(KnowledgeBase::load(Some(drafts.clone())).unwrap()),
        "problem",
        WIKI_API,
        DFHACK_DOCS,
    )
    .await;
    server.abort();
    remove_test_root(&drafts);
    assert!(result.unwrap_err().contains("100-request safety limit"));
}

#[tokio::test]
async fn should_stop_research_when_one_response_exceeds_the_job_tool_limit() {
    let mut response = tool_call_response("unknown", "{}");
    response["choices"][0]["message"]["tool_calls"] = json!((0..=MAX_RESEARCH_TOOL_CALLS)
        .map(|index| json!({
            "id": format!("call-{index}"), "type": "function",
            "function": {"name": "unknown", "arguments": "{}"}
        }))
        .collect::<Vec<_>>());
    let (address, server) = serve_script(vec![response]).await;
    let drafts = drafts_directory();
    let result = research_with_profile(
        &test_profile(address),
        "secret",
        Arc::new(KnowledgeBase::load(Some(drafts.clone())).unwrap()),
        "problem",
        WIKI_API,
        DFHACK_DOCS,
    )
    .await;
    server.abort();
    remove_test_root(&drafts);
    assert!(result.unwrap_err().contains("400-tool safety limit"));
}

#[test]
fn should_parse_tool_suggestions_and_kb_articles_from_fenced_json() {
    let output = parse_output(
        "```json\n{\"tool_suggestions\":[{\"tool\":\"list_zones\",\"suggested_description\":\"...\"}],\"kb_articles\":[{\"id\":\"fuel\",\"title\":\"Fuel\",\"text\":\"A fact.\"}]}\n```",
    )
    .unwrap();
    assert_eq!(output.tool_suggestions.len(), 1);
    assert_eq!(output.tool_suggestions[0].tool, "list_zones");
    assert_eq!(output.kb_articles.len(), 1);
    assert_eq!(output.kb_articles[0].title, "Fuel");
    assert!(parse_output("```json\nnot json\n```").is_err());
}

#[test]
fn should_default_to_empty_lists_when_output_omits_a_field() {
    let output = parse_output("{\"kb_articles\": []}").unwrap();
    assert!(output.tool_suggestions.is_empty());
    assert!(output.kb_articles.is_empty());
}

/// Per-test root directory with a nested `drafts` subdirectory, so the
/// `tool-suggestions` sibling directory `research()` derives from the
/// drafts directory's parent is isolated per test rather than landing in
/// the shared system temp directory.
fn drafts_directory() -> PathBuf {
    std::env::temp_dir()
        .join(format!("dfcompanion-kr-{}", rand::random::<u64>()))
        .join("drafts")
}

fn remove_test_root(drafts: &Path) {
    let root = drafts.parent().unwrap();
    let _ = std::fs::remove_dir_all(root);
}

fn test_profile(address: std::net::SocketAddr) -> crate::ai_config::AiConfiguration {
    crate::ai_config::AiConfiguration {
        id: "test".into(),
        name: "Knowledge Researcher".into(),
        interaction_method: genai::adapter::AdapterKind::OpenAI,
        model_id: "test".into(),
        url: format!("http://{address}/v1/"),
        persona_text: String::new(),
        context_window_tokens: 32768,
        max_output_tokens: 4096,
        reasoning_mode: crate::ai_config::ReasoningMode::Default,
    }
}

fn tool_call_response(call_name: &str, arguments: &str) -> Value {
    json!({
        "id":"tool","object":"chat.completion","created":1,"model":"test",
        "choices":[{"index":0,"message":{"role":"assistant","content":null,
            "tool_calls":[{"id":"one","type":"function","function":{"name":call_name,"arguments":arguments}}]},"finish_reason":"tool_calls"}]
    })
}

fn final_response(content: &str) -> Value {
    json!({
        "id":"answer","object":"chat.completion","created":2,"model":"test",
        "choices":[{"index":0,"message":{"role":"assistant","content":content},"finish_reason":"stop"}]
    })
}

/// A chat-completion mock driven by a fixed response script, popped in
/// order regardless of request content. GET requests (the wiki API) always
/// return one fixed page, since not every scripted test needs the wiki.
#[derive(Clone)]
struct ScriptedMock {
    responses: Arc<Mutex<VecDeque<Value>>>,
}

async fn scripted_handler(
    State(mock): State<ScriptedMock>,
    request: Request<Body>,
) -> impl IntoResponse {
    if request.method() == axum::http::Method::GET {
        if request.uri().path().ends_with("/searchindex.js") {
            return "Search.setIndex({\"docnames\":[\"docs/tools/autolabor\"],\"titles\":[\"autolabor\"],\"terms\":{\"labor\":0},\"titleterms\":{\"autolabor\":0}})".into_response();
        }
        if request.uri().path().ends_with("/docs/tools/autolabor.html") {
            return axum::response::Html("<title>autolabor &mdash; DFHack test documentation</title><div class=\"body\" role=\"main\"><h1>autolabor</h1><p>Documentation evidence about labor.</p></div>").into_response();
        }
        return Json(
            json!({"query":{"pages":[{"title":"Fuel","revisions":[{"revid":42,"slots":{"main":{"content":"Wiki evidence about fuel."}}}]}]}}),
        ).into_response();
    }
    let response = mock
        .responses
        .lock()
        .unwrap()
        .pop_front()
        .expect("no more scripted responses");
    Json(response).into_response()
}

async fn serve_script(
    responses: Vec<Value>,
) -> (std::net::SocketAddr, tokio::task::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let mock = ScriptedMock {
        responses: Arc::new(Mutex::new(responses.into())),
    };
    let server = tokio::spawn(async move {
        axum::serve(
            listener,
            Router::new()
                .fallback(any(scripted_handler))
                .with_state(mock),
        )
        .await
        .unwrap();
    });
    (address, server)
}

/// Content-based mock used only where concurrent, independent conversations
/// must not share mutable state: it decides its response purely from
/// whether the request already contains a tool result, which is a property
/// of each conversation's own history, not of call order.
#[derive(Clone)]
struct ContentBasedMock {
    requests: tokio::sync::mpsc::UnboundedSender<Value>,
}

async fn content_based_handler(
    State(mock): State<ContentBasedMock>,
    request: Request<Body>,
) -> impl IntoResponse {
    if request.method() == axum::http::Method::GET {
        return Json(
            json!({"query":{"pages":[{"title":"Fuel","revisions":[{"revid":42,"slots":{"main":{"content":"Wiki evidence about fuel."}}}]}]}}),
        );
    }
    let body = to_bytes(request.into_body(), 128 * 1024).await.unwrap();
    let body: Value = serde_json::from_slice(&body).unwrap();
    let tool_results = body["messages"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|message| message["role"] == "tool")
        .count();
    let problem = body["messages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|message| message["role"] == "user")
        .unwrap()["content"]
        .to_string();
    let id = if problem.contains("First problem") {
        "first-fuel"
    } else if problem.contains("Second problem") {
        "second-fuel"
    } else {
        "researched-fuel"
    };
    mock.requests.send(body).unwrap();
    if tool_results == 0 {
        Json(tool_call_response("read_wiki", "{\"title\":\"Fuel\"}"))
    } else if tool_results == 1 {
        Json(tool_call_response(
            "reserve_knowledge_id",
            &json!({"id": id}).to_string(),
        ))
    } else {
        Json(final_response(
            &json!({"kb_articles":[{"id":id,"title":"Fuel","text":"A researched fact."}],"tool_suggestions":[]}).to_string(),
        ))
    }
}

#[tokio::test]
async fn should_research_with_wiki_tools_and_save_sourced_kb_article() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let server = tokio::spawn(async move {
        axum::serve(
            listener,
            Router::new()
                .fallback(any(content_based_handler))
                .with_state(ContentBasedMock { requests: tx }),
        )
        .await
        .unwrap();
    });
    let drafts = drafts_directory();
    let knowledge = Arc::new(KnowledgeBase::load(Some(drafts.clone())).unwrap());
    let profile = test_profile(address);
    let outcome = research_with_profile(
        &profile,
        "test-secret",
        knowledge.clone(),
        "The companion is confused about fuel",
        &format!("http://{address}/wiki"),
        DFHACK_DOCS,
    )
    .await
    .unwrap();
    let first = rx.recv().await.unwrap();
    let second = rx.recv().await.unwrap();
    let third = rx.recv().await.unwrap();
    assert!(first.to_string().contains("confused about fuel"));
    assert!(first.to_string().contains("read_wiki"));
    assert!(second.to_string().contains("Wiki evidence about fuel"));
    assert!(third.to_string().contains("reserved"));
    assert_eq!(outcome.saved.len(), 1);
    assert!(outcome.failed.is_empty());
    let article = Article::from_markdown(
        &outcome.saved[0],
        &std::fs::read_to_string(&outcome.saved[0]).unwrap(),
    )
    .unwrap();
    assert_eq!(article.id, "researched-fuel");
    assert_eq!(article.text, "A researched fact.");
    assert!(article.sources[0].contains("oldid=42"));
    assert_eq!(knowledge.read(&article.id).unwrap(), article);
    remove_test_root(&drafts);
    server.abort();
}

#[tokio::test]
async fn should_search_and_read_existing_knowledge_without_live_game_access() {
    let (address, server) = serve_script(vec![
        tool_call_response("search_knowledge", "{\"query\":\"fuel\"}"),
        tool_call_response("read_knowledge", "{\"id\":\"fuel-and-magma-workshops\"}"),
        final_response("{\"kb_articles\":[],\"tool_suggestions\":[]}"),
    ])
    .await;
    let drafts = drafts_directory();
    let base = Arc::new(
        KnowledgeBase::load_for_research(Some(drafts.parent().unwrap().to_owned())).unwrap(),
    );
    let result = research_with_profile(
        &test_profile(address),
        "test",
        base,
        "Check existing knowledge.",
        &format!("http://{address}/wiki"),
        DFHACK_DOCS,
    )
    .await
    .unwrap();
    assert!(result.saved.is_empty() && result.failed.is_empty());
    server.abort();
    remove_test_root(&drafts);
}

#[tokio::test]
async fn should_save_article_when_dfhack_documentation_is_the_only_source() {
    let (address, server) = serve_script(vec![
        tool_call_response("search_dfhack_docs", "{\"query\":\"autolabor\"}"),
        tool_call_response("read_dfhack_docs", "{\"path\":\"docs/tools/autolabor.html\"}"),
        tool_call_response("reserve_knowledge_id", "{\"id\":\"labor-automation\"}"),
        final_response("{\"kb_articles\":[{\"id\":\"labor-automation\",\"title\":\"Labor automation\",\"text\":\"A documented fact.\"}]}"),
    ]).await;
    let drafts = drafts_directory();
    let knowledge = Arc::new(KnowledgeBase::load(Some(drafts.clone())).unwrap());
    let outcome = research_with_profile(
        &test_profile(address),
        "test-secret",
        knowledge.clone(),
        "Explain labor automation.",
        &format!("http://{address}/wiki"),
        &format!("http://{address}/en/stable/"),
    )
    .await
    .unwrap();
    assert!(outcome.failed.is_empty(), "{:?}", outcome.failed);
    assert_eq!(outcome.saved.len(), 1);
    let article = knowledge.read("labor-automation").unwrap();
    assert_eq!(article.sources.len(), 1);
    assert!(article.sources[0].contains("DFHack stable documentation"));
    assert!(article.sources[0].contains(&format!(
        "http://{address}/en/stable/docs/tools/autolabor.html"
    )));
    assert!(article.sources[0].contains("DFHack test documentation"));
    assert!(article.sources[0].contains("consulted"));
    server.abort();
    remove_test_root(&drafts);
}

#[tokio::test]
async fn should_discard_article_when_only_searches_and_failed_documentation_reads_provide_sources()
{
    let (address, server) = serve_script(vec![
        tool_call_response("search_dfhack_docs", "{\"query\":\"labor\"}"),
        tool_call_response("read_dfhack_docs", "{\"path\":\"https://example.com/forbidden.html\"}"),
        tool_call_response("tool_help", "{\"name\":\"list_zones\"}"),
        tool_call_response("reserve_knowledge_id", "{\"id\":\"unsourced\"}"),
        final_response("{\"kb_articles\":[{\"id\":\"unsourced\",\"title\":\"Unsourced\",\"text\":\"No page read.\"}]}"),
    ]).await;
    let drafts = drafts_directory();
    let knowledge = Arc::new(KnowledgeBase::load(Some(drafts.clone())).unwrap());
    let outcome = research_with_profile(
        &test_profile(address),
        "test-secret",
        knowledge,
        "Check sources.",
        &format!("http://{address}/wiki"),
        &format!("http://{address}/en/stable/"),
    )
    .await
    .unwrap();
    assert!(outcome.saved.is_empty());
    assert_eq!(outcome.failed.len(), 1);
    assert!(outcome.failed[0].contains("no wiki or DFHack documentation sources"));
    server.abort();
    remove_test_root(&drafts);
}

#[tokio::test]
async fn should_save_reserved_articles_and_report_unreserved_outputs_individually() {
    let (address, server) = serve_script(vec![
        tool_call_response("read_wiki", "{\"title\":\"Fuel\"}"),
        tool_call_response("reserve_knowledge_id", "{\"id\":\"first-article\"}"),
        tool_call_response("reserve_knowledge_id", "{\"id\":\"second-article\"}"),
        final_response("{\"kb_articles\":[{\"id\":\"first-article\",\"title\":\"First\",\"text\":\"First fact.\"},{\"id\":\"unreserved\",\"title\":\"Unsaved\",\"text\":\"No reservation.\"},{\"id\":\"second-article\",\"title\":\"Second\",\"text\":\"Second fact.\"}],\"tool_suggestions\":[]}"),
    ]).await;
    let drafts = drafts_directory();
    let base = Arc::new(
        KnowledgeBase::load_for_research(Some(drafts.parent().unwrap().to_owned())).unwrap(),
    );
    let outcome = research_with_profile(
        &test_profile(address),
        "test",
        base.clone(),
        "Research multiple facts.",
        &format!("http://{address}/wiki"),
        DFHACK_DOCS,
    )
    .await
    .unwrap();
    assert_eq!(
        outcome
            .saved
            .iter()
            .map(|path| path.file_name().unwrap().to_str().unwrap())
            .collect::<Vec<_>>(),
        vec!["first-article.md", "second-article.md"]
    );
    assert_eq!(outcome.failed.len(), 1);
    assert!(outcome.failed[0].contains("unreserved was not reserved"));
    assert!(base.read("unreserved").is_err());
    server.abort();
    remove_test_root(&drafts);
}

#[tokio::test]
async fn should_release_reserved_id_when_research_output_is_invalid() {
    let (address, server) = serve_script(vec![
        tool_call_response("reserve_knowledge_id", "{\"id\":\"abandoned\"}"),
        tool_call_response("read_wiki", "{\"title\":\"Fuel\"}"),
        final_response("invalid output"),
    ])
    .await;
    let drafts = drafts_directory();
    let base = Arc::new(
        KnowledgeBase::load_for_research(Some(drafts.parent().unwrap().to_owned())).unwrap(),
    );
    let result = research_with_profile(
        &test_profile(address),
        "test",
        base.clone(),
        "Fail after reservation.",
        &format!("http://{address}/wiki"),
        DFHACK_DOCS,
    )
    .await;
    assert!(result.unwrap_err().contains("invalid output JSON"));
    assert!(base.research_drafts().reserve("abandoned").is_ok());
    server.abort();
    remove_test_root(&drafts);
}

#[tokio::test]
async fn should_reject_other_jobs_reservations_and_existing_unmonitored_articles() {
    let drafts = drafts_directory();
    let root = drafts.parent().unwrap();
    let base = Arc::new(KnowledgeBase::load_for_research(Some(root.to_owned())).unwrap());
    let first = base.research_drafts();
    first.reserve("another-job").unwrap();
    std::fs::write(root.join("articles").join("unmonitored.md"), "not yet read").unwrap();
    let mut context = ResearchContext {
        drafts: Arc::new(base.research_drafts()),
        knowledge: base.clone(),
        sources: BTreeSet::new(),
        researched_tools: BTreeSet::new(),
        read_knowledge: false,
        dfhack_docs: dfhack_docs::DfhackDocs::new(DFHACK_DOCS).unwrap(),
    };
    let client = reqwest::Client::new();
    let occupied = research_tool(
        &client,
        "",
        "reserve_knowledge_id",
        json!({"id":"another-job"}),
        &mut context,
    )
    .await;
    assert!(occupied.unwrap_err().contains("another researcher"));
    let existing = research_tool(
        &client,
        "",
        "reserve_knowledge_id",
        json!({"id":"unmonitored"}),
        &mut context,
    )
    .await;
    assert!(existing.unwrap_err().contains("already exists"));
    let live = research_tool(
        &client,
        "",
        "get_fortress_overview",
        json!({}),
        &mut context,
    )
    .await;
    assert!(live.is_err());
    remove_test_root(&drafts);
}

#[tokio::test]
async fn should_save_distinct_articles_when_research_jobs_run_concurrently() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let server = tokio::spawn(async move {
        axum::serve(
            listener,
            Router::new()
                .fallback(any(content_based_handler))
                .with_state(ContentBasedMock { requests: tx }),
        )
        .await
        .unwrap();
    });
    let drafts = drafts_directory();
    let knowledge = Arc::new(KnowledgeBase::load(Some(drafts.clone())).unwrap());
    let profile = test_profile(address);
    let wiki = format!("http://{address}/wiki");
    let (first, second) = tokio::join!(
        research_with_profile(
            &profile,
            "test-secret",
            knowledge.clone(),
            "First problem",
            &wiki,
            DFHACK_DOCS
        ),
        research_with_profile(
            &profile,
            "test-secret",
            knowledge.clone(),
            "Second problem",
            &wiki,
            DFHACK_DOCS
        )
    );
    let first = first.unwrap();
    let second = second.unwrap();
    assert_eq!(first.saved.len(), 1);
    assert_eq!(second.saved.len(), 1);
    assert_ne!(first.saved[0], second.saved[0]);
    assert_eq!(knowledge.candidates().unwrap().len(), 2);
    remove_test_root(&drafts);
    server.abort();
}

#[tokio::test]
async fn should_save_tool_suggestion_when_tool_help_was_called_for_it() {
    let (address, server) = serve_script(vec![
        tool_call_response("tool_help", "{\"name\":\"list_zones\"}"),
        final_response(
            "{\"tool_suggestions\":[{\"tool\":\"list_zones\",\"suggested_description\":\"A clearer description.\"}],\"kb_articles\":[]}",
        ),
    ])
    .await;
    let drafts = drafts_directory();
    let knowledge = Arc::new(KnowledgeBase::load(Some(drafts.clone())).unwrap());
    let profile = test_profile(address);
    let outcome = research_with_profile(
        &profile,
        "test-secret",
        knowledge,
        "The companion misreads list_zones output",
        &format!("http://{address}/wiki"),
        DFHACK_DOCS,
    )
    .await
    .unwrap();
    assert_eq!(outcome.saved.len(), 1);
    assert!(outcome.failed.is_empty());
    let saved = &outcome.saved[0];
    assert_eq!(
        saved.parent().and_then(|parent| parent.file_name()),
        Some(std::ffi::OsStr::new("tool-suggestions"))
    );
    let content = std::fs::read_to_string(saved).unwrap();
    assert!(content.contains("tool = \"list_zones\""));
    assert!(content.contains(ai_tools::tool_description("list_zones").unwrap()));
    assert!(content.contains("A clearer description."));
    remove_test_root(&drafts);
    server.abort();
}

#[tokio::test]
async fn should_save_multiple_output_and_description_suggestions_alongside_a_searchable_article() {
    let (address, server) = serve_script(vec![
        tool_call_response("tool_help", "{\"name\":\"list_zones\"}"),
        tool_call_response("read_wiki", "{\"title\":\"Fuel\"}"),
        tool_call_response("reserve_knowledge_id", "{\"id\":\"fuel\"}"),
        final_response(
            "{\"tool_suggestions\":[{\"tool\":\"list_zones\",\"suggested_description\":\"Clearer description.\"},{\"tool\":\"list_zones\",\"suggested_output\":\"Remove uniquelysuggestedfield to avoid confusion.\"},{\"tool\":\"list_zones\",\"suggested_description\":\"Another description.\",\"suggested_output\":\"Add a field with its reason.\"}],\"kb_articles\":[{\"id\":\"fuel\",\"title\":\"Fuel\",\"text\":\"A researched fact.\"}]}",
        ),
    ])
    .await;
    let drafts = drafts_directory();
    let root = drafts.parent().unwrap().to_path_buf();
    let knowledge = Arc::new(KnowledgeBase::load_for_research(Some(root.clone())).unwrap());
    let outcome = research_with_profile(
        &test_profile(address),
        "test-secret",
        knowledge.clone(),
        "The companion misreads a field",
        &format!("http://{address}/wiki"),
        DFHACK_DOCS,
    )
    .await
    .unwrap();
    assert!(outcome.failed.is_empty());
    assert_eq!(outcome.saved.len(), 4);
    assert_eq!(outcome.saved.iter().collect::<BTreeSet<_>>().len(), 4);
    let suggestions: Vec<_> = outcome
        .saved
        .iter()
        .filter(|path| path.parent() == Some(root.join("tool-suggestions").as_path()))
        .map(|path| std::fs::read_to_string(path).unwrap())
        .collect();
    assert_eq!(suggestions.len(), 3);
    assert!(suggestions
        .iter()
        .any(|text| text.contains("## Suggested description")
            && text.contains("Clearer description.")
            && !text.contains("## Suggested output change")));
    assert!(suggestions
        .iter()
        .any(|text| text.contains("## Suggested output change")
            && text.contains("uniquelysuggestedfield")
            && !text.contains("## Suggested description")));
    assert!(suggestions
        .iter()
        .any(|text| text.contains("Another description.")
            && text.contains("Add a field with its reason.")));
    assert!(outcome
        .saved
        .iter()
        .any(|path| path.parent() == Some(drafts.as_path())));
    assert!(knowledge.refresh().unwrap().is_empty());
    assert_eq!(knowledge.candidates().unwrap().len(), 1);
    assert!(!knowledge.search("researched").unwrap().is_empty());
    assert!(knowledge
        .search("uniquelysuggestedfield")
        .unwrap()
        .is_empty());
    remove_test_root(&drafts);
    server.abort();
}

#[tokio::test]
async fn should_report_invalid_output_suggestions_without_discarding_valid_ones() {
    let (address, server) = serve_script(vec![
        tool_call_response("tool_help", "{\"name\":\"list_zones\"}"),
        final_response(
            "{\"tool_suggestions\":[{\"tool\":\"list_zones\"},{\"tool\":\"list_zones\",\"suggested_output\":\"  \"},{\"tool\":\"get_housing\",\"suggested_output\":\"Remove a field.\"},{\"tool\":\"list_zones\",\"suggested_output\":\"Add a field.\"}],\"kb_articles\":[]}",
        ),
    ])
    .await;
    let drafts = drafts_directory();
    let knowledge = Arc::new(KnowledgeBase::load(Some(drafts.clone())).unwrap());
    let outcome = research_with_profile(
        &test_profile(address),
        "test-secret",
        knowledge,
        "Some problem",
        &format!("http://{address}/wiki"),
        DFHACK_DOCS,
    )
    .await
    .unwrap();
    assert_eq!(outcome.saved.len(), 1);
    assert!(std::fs::read_to_string(&outcome.saved[0])
        .unwrap()
        .contains("Add a field."));
    assert_eq!(outcome.failed.len(), 3);
    assert!(outcome.failed[0].contains("non-empty"));
    assert!(outcome.failed[1].contains("non-empty"));
    assert!(outcome.failed[2].contains("tool_help was not called"));
    remove_test_root(&drafts);
    server.abort();
}

#[tokio::test]
async fn should_discard_tool_suggestion_when_its_tool_was_never_queried_with_tool_help() {
    let (address, server) = serve_script(vec![
        tool_call_response("tool_help", "{\"name\":\"list_zones\"}"),
        final_response(
            "{\"tool_suggestions\":[{\"tool\":\"get_housing\",\"suggested_description\":\"Unrelated.\"}],\"kb_articles\":[]}",
        ),
    ])
    .await;
    let drafts = drafts_directory();
    let knowledge = Arc::new(KnowledgeBase::load(Some(drafts.clone())).unwrap());
    let profile = test_profile(address);
    let outcome = research_with_profile(
        &profile,
        "test-secret",
        knowledge,
        "Some problem",
        &format!("http://{address}/wiki"),
        DFHACK_DOCS,
    )
    .await
    .unwrap();
    assert!(outcome.saved.is_empty());
    assert_eq!(outcome.failed.len(), 1);
    assert!(outcome.failed[0].contains("get_housing"));
    assert!(outcome.failed[0].contains("tool_help was not called"));
    remove_test_root(&drafts);
    server.abort();
}

#[tokio::test]
async fn should_discard_kb_article_when_no_external_source_was_read() {
    let (address, server) = serve_script(vec![
        tool_call_response("tool_help", "{\"name\":\"list_zones\"}"),
        final_response(
            "{\"tool_suggestions\":[],\"kb_articles\":[{\"id\":\"unsourced\",\"title\":\"Unsourced\",\"text\":\"No evidence.\"}]}",
        ),
    ])
    .await;
    let drafts = drafts_directory();
    let knowledge = Arc::new(KnowledgeBase::load(Some(drafts.clone())).unwrap());
    let profile = test_profile(address);
    let outcome = research_with_profile(
        &profile,
        "test-secret",
        knowledge,
        "Some problem",
        &format!("http://{address}/wiki"),
        DFHACK_DOCS,
    )
    .await
    .unwrap();
    assert!(outcome.saved.is_empty());
    assert_eq!(outcome.failed.len(), 1);
    assert!(outcome.failed[0].contains("Unsourced"));
    assert!(outcome.failed[0].contains("no wiki or DFHack documentation sources"));
    remove_test_root(&drafts);
    server.abort();
}

#[tokio::test]
async fn should_fail_when_nothing_was_investigated() {
    let (address, server) = serve_script(vec![final_response("ignored")]).await;
    let drafts = drafts_directory();
    let knowledge = Arc::new(KnowledgeBase::load(Some(drafts.clone())).unwrap());
    let profile = test_profile(address);
    let error = research_with_profile(
        &profile,
        "test-secret",
        knowledge,
        "Some problem",
        &format!("http://{address}/wiki"),
        DFHACK_DOCS,
    )
    .await
    .unwrap_err();
    assert!(error.contains("did not investigate"));
    remove_test_root(&drafts);
    server.abort();
}

#[tokio::test]
async fn should_succeed_with_no_saved_files_when_research_finds_nothing_to_change() {
    let (address, server) = serve_script(vec![
        tool_call_response("tool_help", "{\"name\":\"list_zones\"}"),
        final_response("{\"tool_suggestions\":[],\"kb_articles\":[]}"),
    ])
    .await;
    let drafts = drafts_directory();
    let knowledge = Arc::new(KnowledgeBase::load(Some(drafts.clone())).unwrap());
    let profile = test_profile(address);
    let outcome = research_with_profile(
        &profile,
        "test-secret",
        knowledge,
        "Some problem",
        &format!("http://{address}/wiki"),
        DFHACK_DOCS,
    )
    .await
    .unwrap();
    assert!(outcome.saved.is_empty());
    assert!(outcome.failed.is_empty());
    remove_test_root(&drafts);
    server.abort();
}
