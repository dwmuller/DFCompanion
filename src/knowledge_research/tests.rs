use super::*;
use axum::{
    body::{to_bytes, Body},
    extract::State,
    http::Request,
    response::IntoResponse,
    routing::any,
    Json, Router,
};
use tokio::net::TcpListener;

#[test]
fn should_parse_json_fenced_by_model() {
    let draft = parse_draft("```json\n{\"title\":\"Fuel\",\"text\":\"A fact.\"}\n```").unwrap();
    assert_eq!(draft.title, "Fuel");
    assert_eq!(draft.text, "A fact.");
    assert!(parse_draft("```json\nnot json\n```").is_err());
}

#[derive(Clone)]
struct Mock {
    requests: tokio::sync::mpsc::UnboundedSender<Value>,
}

async fn handler(State(mock): State<Mock>, request: Request<Body>) -> impl IntoResponse {
    if request.method() == axum::http::Method::GET {
        return Json(
            json!({"query":{"pages":[{"title":"Fuel","revisions":[{"revid":42,"slots":{"main":{"content":"Wiki evidence about fuel."}}}]}]}}),
        );
    }
    let body = to_bytes(request.into_body(), 128 * 1024).await.unwrap();
    let body: Value = serde_json::from_slice(&body).unwrap();
    let has_tool_result = body["messages"]
        .as_array()
        .unwrap()
        .iter()
        .any(|message| message["role"] == "tool");
    mock.requests.send(body).unwrap();
    if !has_tool_result {
        Json(json!({
            "id":"tool","object":"chat.completion","created":1,"model":"test",
            "choices":[{"index":0,"message":{"role":"assistant","content":null,
                "tool_calls":[{"id":"one","type":"function","function":{"name":"read_wiki","arguments":"{\"title\":\"Fuel\"}"}}]},"finish_reason":"tool_calls"}]
        }))
    } else {
        Json(json!({
            "id":"answer","object":"chat.completion","created":2,"model":"test",
            "choices":[{"index":0,"message":{"role":"assistant","content":"{\"title\":\"Fuel\",\"text\":\"A researched fact.\"}"},"finish_reason":"stop"}]
        }))
    }
}

#[tokio::test]
async fn should_research_with_separate_tools_and_save_sourced_markdown() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let server = tokio::spawn(async move {
        axum::serve(
            listener,
            Router::new()
                .fallback(any(handler))
                .with_state(Mock { requests: tx }),
        )
        .await
        .unwrap();
    });
    let directory = std::env::temp_dir().join(format!("dfcompanion-kr-{}", rand::random::<u64>()));
    let knowledge = Arc::new(KnowledgeBase::load(Some(directory.clone())).unwrap());
    let profile = crate::ai_config::AiConfiguration {
        id: "test".into(),
        name: "Knowledge Researcher".into(),
        interaction_method: genai::adapter::AdapterKind::OpenAI,
        model_id: "test".into(),
        url: format!("http://{address}/v1/"),
        persona_text: String::new(),
        context_window_tokens: 32768,
        max_output_tokens: 4096,
        reasoning_mode: crate::ai_config::ReasoningMode::Default,
    };
    let path = research_with_profile(
        &profile,
        "test-secret",
        knowledge.clone(),
        "Explain fuel",
        &format!("http://{address}/wiki"),
    )
    .await
    .unwrap();
    let first = rx.recv().await.unwrap();
    let second = rx.recv().await.unwrap();
    assert!(first.to_string().contains("Explain fuel"));
    assert!(first.to_string().contains("read_wiki"));
    assert!(second.to_string().contains("Wiki evidence about fuel"));
    let article = Article::from_markdown(&std::fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(article.text, "A researched fact.");
    assert!(article.sources[0].contains("oldid=42"));
    assert_eq!(knowledge.read(&article.id).unwrap(), article);
    std::fs::remove_file(path).unwrap();
    std::fs::remove_dir(directory).unwrap();
    server.abort();
}

#[tokio::test]
async fn should_save_distinct_drafts_when_research_jobs_run_concurrently() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let server = tokio::spawn(async move {
        axum::serve(
            listener,
            Router::new()
                .fallback(any(handler))
                .with_state(Mock { requests: tx }),
        )
        .await
        .unwrap();
    });
    let directory = std::env::temp_dir().join(format!("dfcompanion-kr-{}", rand::random::<u64>()));
    let knowledge = Arc::new(KnowledgeBase::load(Some(directory.clone())).unwrap());
    let profile = crate::ai_config::AiConfiguration {
        id: "test".into(),
        name: "Knowledge Researcher".into(),
        interaction_method: genai::adapter::AdapterKind::OpenAI,
        model_id: "test".into(),
        url: format!("http://{address}/v1/"),
        persona_text: String::new(),
        context_window_tokens: 32768,
        max_output_tokens: 4096,
        reasoning_mode: crate::ai_config::ReasoningMode::Default,
    };
    let wiki = format!("http://{address}/wiki");
    let (first, second) = tokio::join!(
        research_with_profile(
            &profile,
            "test-secret",
            knowledge.clone(),
            "First topic",
            &wiki
        ),
        research_with_profile(
            &profile,
            "test-secret",
            knowledge.clone(),
            "Second topic",
            &wiki
        )
    );
    let first = first.unwrap();
    let second = second.unwrap();
    assert_ne!(first, second);
    assert_eq!(knowledge.candidates().unwrap().len(), 2);
    std::fs::remove_file(first).unwrap();
    std::fs::remove_file(second).unwrap();
    std::fs::remove_dir(directory).unwrap();
    server.abort();
}
