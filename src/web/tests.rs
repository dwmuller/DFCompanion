use super::*;
use crate::ai_config::AiConfiguration;
use crate::app::{ChatState, CompanionApp};
use axum::body::to_bytes;
use tower::ServiceExt;

fn router(app: Arc<CompanionApp>) -> Router {
    super::router(app, 3000)
}

#[tokio::test]
async fn should_reject_focus_setting_changes_in_read_only_mode() {
    let app = crate::app::tests::new_for_test_with_mode(true);
    let response = router(app.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/settings/chat-focus")
                .header(header::HOST, HTTP_HOST)
                .header(header::ORIGIN, HTTP_ORIGIN)
                .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
                .header("HX-Request", "true")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    assert!(app.settings.chat_autofocus().unwrap());
}

#[tokio::test]
async fn should_require_matching_origin_for_focus_setting_changes() {
    let response = router(crate::app::tests::new_for_test())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/settings/chat-focus")
                .header(header::HOST, HTTP_HOST)
                .header(header::ORIGIN, "http://example.org")
                .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
                .body(Body::from("enabled=false"))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn should_enforce_host_and_origin_on_selected_port() {
    let service = super::router(crate::app::tests::new_for_test(), 3001);
    for (host, origin, expected) in [
        (
            "127.0.0.1:3001",
            "http://127.0.0.1:3001",
            StatusCode::NO_CONTENT,
        ),
        (
            "127.0.0.1:3001",
            "http://127.0.0.1:3000",
            StatusCode::FORBIDDEN,
        ),
        (
            "127.0.0.1:3000",
            "http://127.0.0.1:3000",
            StatusCode::FORBIDDEN,
        ),
        (
            "localhost:3001",
            "http://localhost:3001",
            StatusCode::FORBIDDEN,
        ),
    ] {
        let response = service
            .clone()
            .oneshot(
                Request::builder()
                    .method("PUT")
                    .uri("/api/companion-pause")
                    .header(header::HOST, host)
                    .header(header::ORIGIN, origin)
                    .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
                    .body(Body::from("paused=true"))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), expected, "{host} {origin}");
    }
}

#[tokio::test]
async fn should_share_chat_focus_preference_between_page_requests() {
    let app = crate::app::tests::new_for_test();
    let response = router(app.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/settings/chat-focus")
                .header(header::HOST, HTTP_HOST)
                .header(header::ORIGIN, HTTP_ORIGIN)
                .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
                .header("HX-Request", "true")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    assert!(std::str::from_utf8(&body)
        .unwrap()
        .contains("data-enabled=\"false\""));
    assert!(std::str::from_utf8(&body)
        .unwrap()
        .contains("data-preference-value=\"false\""));
    assert!(!std::str::from_utf8(&body).unwrap().contains("Saved"));

    let response = router(app)
        .oneshot(
            Request::builder()
                .uri("/")
                .header(header::HOST, HTTP_HOST)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    let document = scraper::Html::parse_document(std::str::from_utf8(&body).unwrap());
    assert_eq!(
        document
            .select(&scraper::Selector::parse("#message[autofocus]").unwrap())
            .count(),
        0
    );
    assert_eq!(
        document
            .select(&scraper::Selector::parse("#chat-autofocus:not([checked])").unwrap())
            .count(),
        1
    );
}

fn global_settings_body(
    currency_symbol: &str,
    persona_id: &str,
    model_id: &str,
    action: &str,
) -> String {
    url::form_urlencoded::Serializer::new(String::new())
        .append_pair("currency_symbol", currency_symbol)
        .append_pair("persona_id", persona_id)
        .append_pair("model_id", model_id)
        .append_pair("action", action)
        .finish()
}

#[tokio::test]
async fn should_share_currency_symbol_across_cost_display_and_price_fields() {
    let app = crate::app::tests::new_for_test();
    let response = router(app.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/global-settings")
                .header(header::HOST, HTTP_HOST)
                .header(header::ORIGIN, HTTP_ORIGIN)
                .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
                .header("HX-Request", "true")
                .header("HX-Current-URL", "http://127.0.0.1:3000/")
                .body(Body::from(global_settings_body(
                    "€",
                    "builtin-default",
                    "",
                    "apply",
                )))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    let body = std::str::from_utf8(&body).unwrap();
    assert!(body.contains("data-saved-currency=\"€\""));
    assert!(body.contains("€0.000"));
    assert!(body.contains("id=\"estimated-cost\""));
    assert_eq!(app.settings.currency_symbol().unwrap(), "€");

    let response = router(app.clone())
        .oneshot(
            Request::builder()
                .uri("/")
                .header(header::HOST, HTTP_HOST)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    assert!(std::str::from_utf8(&body).unwrap().contains("€0.000"));

    let response = router(app)
        .oneshot(
            Request::builder()
                .uri("/fragments/global-settings")
                .header(header::HOST, HTTP_HOST)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    let dialog = scraper::Html::parse_fragment(std::str::from_utf8(&body).unwrap());
    let selected = dialog
        .select(&scraper::Selector::parse("#currency-symbol option[selected]").unwrap())
        .next()
        .unwrap();
    assert_eq!(selected.value().attr("value"), Some("€"));
}

#[tokio::test]
async fn should_render_model_price_fields_with_the_saved_currency_symbol() {
    let app = crate::app::tests::new_for_test();
    app.ai
        .configurations
        .create(
            "Priced",
            genai::adapter::AdapterKind::OpenAI,
            "gpt-test",
            "https://api.openai.com/v1/",
            "Use the provided evidence.",
        )
        .unwrap();
    app.settings.set_currency_symbol("£").unwrap();

    let response = router(app)
        .oneshot(
            Request::builder()
                .uri("/ai-configurations")
                .header(header::HOST, HTTP_HOST)
                .header("HX-Request", "true")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    let document = scraper::Html::parse_fragment(std::str::from_utf8(&body).unwrap());
    let labels = document
        .select(&scraper::Selector::parse(".token-price-grid label").unwrap())
        .map(|element| element.text().collect::<String>())
        .collect::<Vec<_>>();
    let unique: std::collections::BTreeSet<&str> = labels.iter().map(String::as_str).collect();
    assert_eq!(unique.len(), 3, "{labels:?}");
    let notes = document
        .select(&scraper::Selector::parse(".token-price-note").unwrap())
        .map(|element| element.text().collect::<String>())
        .collect::<Vec<_>>();
    assert!(
        notes
            .iter()
            .any(|note| note.contains("Prices in £ per 1M tokens.")),
        "{notes:?}"
    );
}

#[tokio::test]
async fn should_reject_global_settings_changes_from_other_origins_and_read_only_mode() {
    let response = router(crate::app::tests::new_for_test())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/global-settings")
                .header(header::HOST, HTTP_HOST)
                .header(header::ORIGIN, "http://example.org")
                .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
                .body(Body::from(global_settings_body(
                    "€",
                    "builtin-default",
                    "",
                    "apply",
                )))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::FORBIDDEN);

    let app = crate::app::tests::new_for_test_with_mode(true);
    let response = router(app.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/global-settings")
                .header(header::HOST, HTTP_HOST)
                .header(header::ORIGIN, HTTP_ORIGIN)
                .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
                .header("HX-Request", "true")
                .body(Body::from(global_settings_body(
                    "€",
                    "builtin-default",
                    "",
                    "apply",
                )))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    assert!(String::from_utf8_lossy(&body).contains("read-only"));
    assert_eq!(app.settings.currency_symbol().unwrap(), "$");
}

#[tokio::test]
async fn should_save_all_global_settings_together_and_reject_unknown_choices() {
    let app = crate::app::tests::new_for_test();
    let provider = app
        .ai
        .configurations
        .create_provider(
            "Example",
            genai::adapter::AdapterKind::OpenAI,
            "https://example.com/",
        )
        .unwrap();
    let profile = crate::ai_config::tests::create_model_for_provider(
        &app.ai.configurations,
        &provider,
        "My Profile",
        "example-model",
    )
    .unwrap();
    let persona = app
        .ai
        .configurations
        .create_persona("Chronicler", "Record events.")
        .unwrap();

    for (currency_symbol, persona_id, model_id, expected) in [
        (
            "not a symbol",
            persona.as_str(),
            profile.id.as_str(),
            StatusCode::BAD_REQUEST,
        ),
        (
            "€",
            "missing-persona",
            profile.id.as_str(),
            StatusCode::BAD_REQUEST,
        ),
        (
            "€",
            persona.as_str(),
            "missing-model",
            StatusCode::BAD_REQUEST,
        ),
        ("€", "", "", StatusCode::BAD_REQUEST),
    ] {
        let mut body = global_settings_body(currency_symbol, persona_id, model_id, "apply");
        if currency_symbol == "€" && persona_id.is_empty() {
            body = body.replace("action=apply", "action=close");
        }
        let response = router(app.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/global-settings")
                    .header(header::HOST, HTTP_HOST)
                    .header(header::ORIGIN, HTTP_ORIGIN)
                    .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
                    .header("HX-Request", "true")
                    .body(Body::from(body))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(
            response.status(),
            expected,
            "{currency_symbol} {persona_id} {model_id}"
        );
        assert_eq!(app.settings.currency_symbol().unwrap(), "$");
        assert_eq!(
            app.ai.configurations.list_personas().unwrap().1.as_deref(),
            Some("builtin-default")
        );
        assert_eq!(app.ai.configurations.list().unwrap().1, None);
    }

    for action in ["apply", "ok"] {
        let response = router(app.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/global-settings")
                    .header(header::HOST, HTTP_HOST)
                    .header(header::ORIGIN, HTTP_ORIGIN)
                    .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
                    .header("HX-Request", "true")
                    .body(Body::from(global_settings_body(
                        "€",
                        &persona,
                        &profile.id,
                        action,
                    )))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        let html = String::from_utf8(body.to_vec()).unwrap();
        let document = scraper::Html::parse_fragment(&html);
        assert_eq!(
            document
                .select(&scraper::Selector::parse("#global-persona option[selected]").unwrap())
                .next()
                .unwrap()
                .value()
                .attr("value"),
            Some(persona.as_str())
        );
        assert_eq!(
            document
                .select(&scraper::Selector::parse("#global-model option[selected]").unwrap())
                .next()
                .unwrap()
                .value()
                .attr("value"),
            Some(profile.id.as_str())
        );
        assert_eq!(
            document
                .select(&scraper::Selector::parse("#currency-symbol option[selected]").unwrap())
                .next()
                .unwrap()
                .value()
                .attr("value"),
            Some("€")
        );
        assert!(!html.contains("Saved"));
        assert!(!html.contains("global-settings-status"));
        assert!(html.contains("id=\"global-settings-form\""));
        assert_eq!(app.settings.currency_symbol().unwrap(), "€");
        assert_eq!(
            app.ai.configurations.list_personas().unwrap().1.as_deref(),
            Some(persona.as_str())
        );
        assert_eq!(
            app.ai.configurations.list().unwrap().1.as_deref(),
            Some(profile.id.as_str())
        );
    }

    let response = router(app.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/global-settings")
                .header(header::HOST, HTTP_HOST)
                .header(header::ORIGIN, HTTP_ORIGIN)
                .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
                .header("HX-Request", "true")
                .header("HX-Current-URL", "http://127.0.0.1:3000/")
                .body(Body::from(global_settings_body(
                    "€",
                    &persona,
                    &profile.id,
                    "apply",
                )))
                .unwrap(),
        )
        .await
        .unwrap();
    let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    let html = String::from_utf8(body.to_vec()).unwrap();
    assert!(html.contains("hx-target=\"#active-configuration\""));
    assert!(html.contains("hx-target=\"#persona-selector\""));
    assert!(html.contains("id=\"estimated-cost\""));
}

#[tokio::test]
async fn should_share_saved_theme_across_all_pages() {
    let app = crate::app::tests::new_for_test();
    for theme in ["light", "dark", "system", "light"] {
        if app.settings.theme().unwrap().key() != theme {
            let response = router(app.clone())
                .oneshot(
                    Request::builder()
                        .method("POST")
                        .uri("/settings/theme")
                        .header(header::HOST, HTTP_HOST)
                        .header(header::ORIGIN, HTTP_ORIGIN)
                        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
                        .header("HX-Request", "true")
                        .body(Body::from(format!("theme={theme}")))
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::OK);
            let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
            assert!(std::str::from_utf8(&body)
                .unwrap()
                .contains(&format!("data-preference-value=\"{theme}\"")));
            assert!(!std::str::from_utf8(&body).unwrap().contains("Saved"));
        }
        for page in [
            "/",
            "/knowledge",
            "/ai-configurations",
            "/ai-providers",
            "/ai-personas",
        ] {
            let response = router(app.clone())
                .oneshot(
                    Request::builder()
                        .uri(page)
                        .header(header::HOST, HTTP_HOST)
                        .header("HX-Request", "true")
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::OK, "{page}");
            let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
            let document = scraper::Html::parse_document(std::str::from_utf8(&body).unwrap());
            if page.starts_with("/ai-") {
                assert_eq!(
                    document
                        .select(&scraper::Selector::parse("#management-list").unwrap())
                        .count(),
                    1
                );
                assert_eq!(
                    document
                        .select(&scraper::Selector::parse("[data-theme]").unwrap())
                        .count(),
                    0
                );
                continue;
            }
            assert_eq!(
                document
                    .select(
                        &scraper::Selector::parse(&format!("html[data-theme={theme}]")).unwrap()
                    )
                    .count(),
                1,
                "{page}"
            );
            if page == "/knowledge" {
                // Reference pages open in their own window: they keep the theme
                // but have no menu, theme toggle or preferences script.
                assert_eq!(
                    document
                        .select(&scraper::Selector::parse("#theme-form").unwrap())
                        .count(),
                    0,
                    "{page}"
                );
                assert_eq!(
                    document
                        .select(
                            &scraper::Selector::parse("script[src='/assets/preferences.js']")
                                .unwrap()
                        )
                        .count(),
                    0,
                    "{page}"
                );
                assert_eq!(
                    document
                        .select(&scraper::Selector::parse(".reference-title").unwrap())
                        .next()
                        .map(|node| node.text().collect::<String>())
                        .as_deref(),
                    Some("Game knowledge"),
                    "{page}"
                );
                continue;
            }
            let selected: Vec<_> = document
                .select(&scraper::Selector::parse("#theme-form input[checked]").unwrap())
                .collect();
            assert_eq!(selected.len(), 1, "{page}");
            assert_eq!(selected[0].value().attr("value"), Some(theme), "{page}");
            assert_eq!(
                document
                    .select(
                        &scraper::Selector::parse("script[src='/assets/preferences.js']").unwrap()
                    )
                    .count(),
                1,
                "{page}"
            );
            if page == "/" {
                assert_eq!(
                    document
                        .select(
                            &scraper::Selector::parse("#chat-autofocus[type=checkbox][checked]")
                                .unwrap()
                        )
                        .count(),
                    1
                );
                assert_eq!(
                    document
                        .select(
                            &scraper::Selector::parse(
                                "button[popovertarget=chat-focus-help][aria-label]"
                            )
                            .unwrap()
                        )
                        .count(),
                    1
                );
                assert_eq!(
                    document
                        .select(
                            &scraper::Selector::parse(
                                "#chat-focus-form button[type=submit], #chat-focus-form select"
                            )
                            .unwrap()
                        )
                        .count(),
                    0
                );
            }
        }
    }
}

#[tokio::test]
async fn should_reject_invalid_or_disallowed_theme_changes() {
    for (read_only, origin, body, expected) in [
        (true, HTTP_ORIGIN, "theme=dark", StatusCode::FORBIDDEN),
        (
            false,
            "http://example.org",
            "theme=dark",
            StatusCode::FORBIDDEN,
        ),
        (
            false,
            HTTP_ORIGIN,
            "theme=auto",
            StatusCode::UNPROCESSABLE_ENTITY,
        ),
        (false, HTTP_ORIGIN, "", StatusCode::UNPROCESSABLE_ENTITY),
    ] {
        let app = crate::app::tests::new_for_test_with_mode(read_only);
        let response = router(app.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/settings/theme")
                    .header(header::HOST, HTTP_HOST)
                    .header(header::ORIGIN, origin)
                    .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
                    .header("HX-Request", "true")
                    .body(Body::from(body))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), expected);
        assert_eq!(app.settings.theme().unwrap(), crate::settings::Theme::Light);
    }
}

async fn next_event_containing(
    stream: &mut (impl tokio_stream::Stream<Item = Result<axum::body::Bytes, axum::Error>> + Unpin),
    expected: &str,
) -> String {
    tokio::time::timeout(std::time::Duration::from_secs(2), async {
        loop {
            let chunk = stream.next().await.unwrap().unwrap();
            let event = String::from_utf8(chunk.to_vec()).unwrap();
            if event.contains(expected) {
                return event;
            }
        }
    })
    .await
    .expect("expected event should be sent")
}

#[tokio::test]
async fn should_not_expose_superseded_event_streams() {
    let app = crate::app::tests::new_for_test();
    for path in [
        "/events",
        "/chat-state",
        "/lifecycle-state",
        "/rollback-floor-events",
        "/checkin-state",
    ] {
        let response = router(app.clone())
            .oneshot(
                Request::builder()
                    .uri(path)
                    .header(header::HOST, HTTP_HOST)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::NOT_FOUND, "{path}");
    }
}

#[tokio::test]
async fn should_render_provider_drafts_without_reading_credential_values() {
    use std::{io::Write, sync::Mutex};
    use tracing::instrument::WithSubscriber;

    struct Writer(Arc<Mutex<Vec<u8>>>);
    impl Write for Writer {
        fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().write(data)
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    let output = Arc::new(Mutex::new(Vec::new()));
    let writer = output.clone();
    let subscriber = tracing_subscriber::fmt()
        .without_time()
        .with_ansi(false)
        .with_max_level(tracing::Level::DEBUG)
        .with_writer(move || Writer(writer.clone()))
        .finish();
    let response = router(crate::app::tests::new_for_test())
        .oneshot(
            Request::builder()
                .uri("/ai-providers")
                .header(header::HOST, HTTP_HOST)
                .header("HX-Request", "true")
                .body(Body::empty())
                .unwrap(),
        )
        .with_subscriber(subscriber)
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let trace = String::from_utf8(output.lock().unwrap().clone()).unwrap();
    assert!(!trace.contains("credential vault lookup"));
}

#[tokio::test]
async fn should_render_fortress_settings_outside_the_management_popover() {
    let response = router(crate::app::tests::new_for_test())
        .oneshot(
            Request::builder()
                .uri("/")
                .header(header::HOST, HTTP_HOST)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let html = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    let document = scraper::Html::parse_document(std::str::from_utf8(&html).unwrap());
    let selector = scraper::Selector::parse("body > #fortress-settings").unwrap();
    assert_eq!(document.select(&selector).count(), 1);
}

#[tokio::test]
async fn should_render_fortress_settings_unavailable_info_without_a_fortress() {
    let response = router(crate::app::tests::new_for_test())
        .oneshot(
            Request::builder()
                .uri("/fragments/fortress-settings")
                .header(header::HOST, HTTP_HOST)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let html = String::from_utf8(
        to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap()
            .to_vec(),
    )
    .unwrap();
    assert!(html.contains("are available when a fortress"));
    assert!(!html.contains("id=\"fortress-settings-form\""));
}

fn fortress_settings_test_app() -> Arc<CompanionApp> {
    let app = crate::app::tests::new_for_test();
    crate::app::tests::load_fortress_for_test(
        &app,
        crate::game_state::LifecycleSnapshot {
            world_loaded: true,
            map_loaded: true,
            fortress_name: "Test fortress".into(),
            session_id: Some("a".into()),
            fortress_persona_id: Some("builtin-default".into()),
            checkin: Some(crate::game_state::CheckinSettings {
                interval: Some(2400),
                revision: 1,
                event_turns: true,
                event_revision: 1,
            }),
        },
    );
    app
}

#[tokio::test]
async fn should_render_current_fortress_settings_as_editable_draft() {
    let response = router(fortress_settings_test_app())
        .oneshot(
            Request::builder()
                .uri("/fragments/fortress-settings")
                .header(header::HOST, HTTP_HOST)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    let document = scraper::Html::parse_document(std::str::from_utf8(&body).unwrap());
    for selector in [
        "select[name=persona_id] option[value=builtin-default][selected]",
        "input[name=event_turns][checked]",
        "input[name=periodic_turns][checked]",
    ] {
        assert_eq!(
            document
                .select(&scraper::Selector::parse(selector).unwrap())
                .count(),
            1
        );
    }
}

#[tokio::test]
async fn should_not_write_unchanged_fortress_settings() {
    let response = router(fortress_settings_test_app())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/fortress-settings")
                .header(header::HOST, HTTP_HOST)
                .header(header::ORIGIN, HTTP_ORIGIN)
                .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
                .body(Body::from(
                    "session_id=a&persona_id=builtin-default&event_turns=on&periodic_turns=on",
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::NO_CONTENT);
}

#[tokio::test]
async fn should_reject_fortress_settings_from_an_old_session() {
    let response = router(fortress_settings_test_app())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/fortress-settings")
                .header(header::HOST, HTTP_HOST)
                .header(header::ORIGIN, HTTP_ORIGIN)
                .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
                .body(Body::from("session_id=b&persona_id=&event_turns=on"))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::CONFLICT);
}

#[tokio::test]
async fn should_validate_the_persona_before_saving_other_fortress_settings() {
    let response = router(fortress_settings_test_app())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/fortress-settings")
                .header(header::HOST, HTTP_HOST)
                .header(header::ORIGIN, HTTP_ORIGIN)
                .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
                .body(Body::from("session_id=a&persona_id=missing"))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::CONFLICT);
    let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    assert!(String::from_utf8_lossy(&body).contains("Choose an existing Persona."));
}

#[tokio::test]
async fn should_show_the_effective_system_text_for_the_current_persona() {
    let app = crate::app::tests::new_for_test();
    let global_persona = app
        .ai
        .configurations
        .create_persona("Global voice", "Global instructions.")
        .unwrap();
    app.ai
        .configurations
        .set_active_persona(Some(&global_persona))
        .unwrap();
    let fortress_persona = app
        .ai
        .configurations
        .create_persona("Fortress voice", "Fortress instructions.")
        .unwrap();

    let response = router(app.clone())
        .oneshot(
            Request::builder()
                .uri("/fragments/help/system-text")
                .header(header::HOST, HTTP_HOST)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let html = String::from_utf8(
        to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap()
            .to_vec(),
    )
    .unwrap();
    assert!(
        html.contains("Your role is to act as a companion to a player of the game Dwarf Fortress")
    );
    assert!(html.contains("Global instructions."));
    assert!(!html.contains("Fortress instructions."));

    crate::app::tests::load_fortress_for_test(
        &app,
        crate::game_state::LifecycleSnapshot {
            world_loaded: true,
            map_loaded: true,
            fortress_name: "Test fortress".into(),
            session_id: Some("a".into()),
            fortress_persona_id: Some(fortress_persona),
            checkin: None,
        },
    );
    let response = router(app)
        .oneshot(
            Request::builder()
                .uri("/fragments/help/system-text")
                .header(header::HOST, HTTP_HOST)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let html = String::from_utf8(
        to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap()
            .to_vec(),
    )
    .unwrap();
    assert!(html.contains("Fortress instructions."));
    assert!(!html.contains("Global instructions."));
}

#[tokio::test]
async fn should_show_the_tool_definitions_sent_with_every_request() {
    let response = router(crate::app::tests::new_for_test())
        .oneshot(
            Request::builder()
                .uri("/fragments/help/tool-descriptions")
                .header(header::HOST, HTTP_HOST)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let html = String::from_utf8(
        to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap()
            .to_vec(),
    )
    .unwrap();
    assert!(html.contains("with every conversation request"));
    assert!(html.contains("<div class=\"notification-automatic-label\">tool_help</div>"));
    assert!(html.contains("&#34;additionalProperties&#34;: false"));
}

#[tokio::test]
async fn should_open_help_topics_as_dialogs_and_game_knowledge_in_a_new_tab() {
    let response = router(crate::app::tests::new_for_test())
        .oneshot(
            Request::builder()
                .uri("/")
                .header(header::HOST, HTTP_HOST)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let html = String::from_utf8(
        to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap()
            .to_vec(),
    )
    .unwrap();
    let document = scraper::Html::parse_document(&html);
    let select = |selector: &str| scraper::Selector::parse(selector).unwrap();
    assert!(!html.contains("<summary>Getting started</summary>"));
    assert!(!html.contains("<summary>DFHack connection</summary>"));
    for (dialog_id, title, expected_text) in [
        (
            "help-getting-started-popover",
            "Getting started",
            "You remain in control of the game.",
        ),
        (
            "help-dfhack-connection-popover",
            "DFHack connection",
            "inspect saved chat data",
        ),
    ] {
        let trigger = format!(
            "button.navigation-dialog-trigger[popovertarget={dialog_id}][aria-haspopup=dialog]"
        );
        assert_eq!(document.select(&select(&trigger)).count(), 1, "{dialog_id}");
        let dialog = document
            .select(&select(&format!("#{dialog_id}[popover][role=dialog]")))
            .next()
            .expect("help dialog should exist");
        let title_id = dialog.value().attr("aria-labelledby").unwrap();
        let heading = document
            .select(&select(&format!("#{title_id}")))
            .next()
            .unwrap();
        assert_eq!(heading.value().name(), "h2");
        assert_eq!(heading.text().collect::<String>().trim(), title);
        let content = document
            .select(&select(&format!("#{dialog_id} .help-dialog-content")))
            .next()
            .unwrap();
        assert!(content.text().collect::<String>().contains(expected_text));
    }
    assert_eq!(
        document
            .select(&select(
                "#help-dfhack-connection-popover #copy-dfhack-command"
            ))
            .count(),
        1
    );

    let link = document
        .select(&select("a.navigation-external-link"))
        .next()
        .expect("game knowledge link should exist");
    assert_eq!(link.value().attr("href"), Some("/knowledge"));
    assert_eq!(link.value().attr("target"), Some("_blank"));
    let rel = link.value().attr("rel").unwrap();
    assert!(rel.split_whitespace().any(|value| value == "noopener"));
    assert!(rel.split_whitespace().any(|value| value == "noreferrer"));
    let link_text = link.text().collect::<String>();
    assert!(link_text.starts_with("Game knowledge"));
    assert!(link_text.contains("(opens in a DFCompanion window)"));
    let serialized = link.html();
    let text_position = serialized.find("Game knowledge").unwrap();
    let icon_position = serialized.find("<svg").unwrap();
    assert!(text_position < icon_position);
    assert!(serialized[icon_position..].contains("navigation-external-icon"));
    assert!(serialized[icon_position..].contains("aria-hidden=\"true\""));
}

#[tokio::test]
async fn should_expose_shared_navigation_and_chat_controls_on_their_pages() {
    let app = crate::app::tests::new_for_test();
    for path in [
        "/",
        "/ai-configurations",
        "/ai-providers",
        "/ai-personas",
        "/knowledge",
    ] {
        let response = router(app.clone())
            .oneshot(
                Request::builder()
                    .uri(path)
                    .header(header::HOST, HTTP_HOST)
                    .header("HX-Request", "true")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK, "{path}");
        let html = String::from_utf8(
            to_bytes(response.into_body(), usize::MAX)
                .await
                .unwrap()
                .to_vec(),
        )
        .unwrap();
        if path.starts_with("/ai-") {
            assert!(html.contains("id=\"management-list\""), "{path}");
            assert!(!html.contains("<nav"), "{path}");
            continue;
        }
        if path == "/knowledge" {
            // Reference pages open in their own window without the main menu.
            assert!(!html.contains("aria-label=\"Main navigation\""), "{path}");
            assert!(html.contains("class=\"reference-header\""), "{path}");
            assert!(
                html.contains("<title>Game knowledge - DFCompanion</title>"),
                "{path}"
            );
            assert!(
                html.contains("src=\"/assets/dfcompanion-logo.svg\" alt=\"\""),
                "{path}"
            );
            assert!(!html.contains("<summary>Help</summary>"), "{path}");
            continue;
        }
        assert!(html.contains("aria-label=\"Main navigation\""), "{path}");
        assert!(
            html.contains("src=\"/assets/dfcompanion-logo.svg\" alt=\"\""),
            "{path}"
        );
        assert!(
            html.contains("<link rel=\"icon\" type=\"image/x-icon\" href=\"/assets/favicon.ico\">"),
            "{path}"
        );
        assert!(
            html.contains(
                "<link rel=\"icon\" type=\"image/svg+xml\" href=\"/assets/favicon.svg\">"
            ),
            "{path}"
        );
        assert!(
            !html.contains(
                "<link rel=\"icon\" type=\"image/svg+xml\" href=\"/assets/dfcompanion-logo.svg\">"
            ),
            "{path}"
        );
        assert!(html.contains("href=\"/ai-configurations\""), "{path}");
        assert!(html.contains("href=\"/ai-providers\""), "{path}");
        assert!(html.contains("href=\"/ai-personas\""), "{path}");
        assert!(html.contains("href=\"/knowledge\""), "{path}");
        assert!(
            html.contains("hx-get=\"/fragments/help/system-text\""),
            "{path}"
        );
        assert!(
            html.contains("hx-get=\"/fragments/help/tool-descriptions\""),
            "{path}"
        );
        assert!(html.contains("id=\"help-system-text-popover\""), "{path}");
        assert!(
            html.contains("id=\"help-tool-descriptions-popover\""),
            "{path}"
        );
        assert!(
            html.find("<summary>View</summary>").unwrap()
                < html.find("<summary>Settings</summary>").unwrap(),
            "{path}"
        );
        assert!(
            html.find("<summary>Settings</summary>").unwrap()
                < html.find("<summary>Help</summary>").unwrap(),
            "{path}"
        );
        assert!(html.contains("id=\"global-settings-popover\""), "{path}");
        assert!(
            html.contains("hx-get=\"/fragments/global-settings\""),
            "{path}"
        );
        assert!(!html.contains("id=\"currency-form\""), "{path}");
        assert!(!html.contains("<summary>Fortress</summary>"), "{path}");
        if path == "/" {
            assert!(
                html.contains("<label class=\"visually-hidden\" for=\"message\">Message</label>")
            );
            assert!(html.contains("<legend id=\"composer-hint\" class=\"composer-hint\">"));
            assert!(html.contains("aria-describedby=\"composer-hint\""));
            let composer = html
                .split("<fieldset class=\"composer-frame\">")
                .nth(1)
                .unwrap()
                .split("</fieldset>")
                .next()
                .unwrap();
            let editor_form_end = composer.find("</form>").unwrap();
            let controls_start = composer.find("<div class=\"chat-controls\">").unwrap();
            assert!(editor_form_end < controls_start);
            assert!(composer[controls_start..].contains("form=\"chat-form\""));
            assert!(!composer.contains("/api/companion-pause"));
            assert!(html.contains("hx-put=\"/api/companion-pause\""));
            assert!(html.contains("id=\"management-popover\""));
            assert!(html.contains("id=\"fortress-settings\""));
            assert!(html.contains("id=\"fortress-settings-content\""));
            assert!(html.contains("id=\"fortress-settings-trigger\" class=\"navigation-menu-action\" type=\"button\" disabled"));
            assert!(html.contains("id=\"management-content\""));
            assert!(html.contains("/assets/ai-configurations.js"));
            assert_eq!(html.matches("hx-sse:connect=").count(), 1);
            assert!(html.contains("hx-sse:connect=\"/ui-events\""));
            let conversation = html
                .split("<section class=\"conversation-section\"")
                .nth(1)
                .unwrap();
            let heading = conversation
                .split("<div id=\"notifications\"")
                .next()
                .unwrap();
            assert!(heading.contains("popovertarget=\"notification-filters\""));
            assert!(heading.contains("aria-label=\"Filter conversation messages\""));
            assert!(!html.contains("<summary>Companion check-ins</summary>"));
            for id in [
                "checkin-control",
                "show-diagnostic",
                "show-tracing",
                "persona-selector",
                "active-configuration",
            ] {
                assert_eq!(html.matches(&format!("id=\"{id}\"")).count(), 1, "{id}");
            }
        } else {
            assert!(!html.contains("href=\"/#fortress-settings\""), "{path}");
            assert!(
                !html.contains("popovertarget=\"notification-filters\""),
                "{path}"
            );
            assert!(!html.contains("id=\"event-turns\""), "{path}");
        }
        assert!(!html.contains("Back to chat"), "{path}");
    }
}

#[tokio::test]
async fn should_allow_only_same_origin_images_in_the_page_security_policy() {
    let response = router(crate::app::tests::new_for_test())
        .oneshot(
            Request::builder()
                .uri("/")
                .header(header::HOST, HTTP_HOST)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let policy = response.headers()[header::CONTENT_SECURITY_POLICY]
        .to_str()
        .unwrap();
    let directives: Vec<_> = policy.split(';').map(str::trim).collect();
    assert!(directives.contains(&"default-src 'none'"));
    assert!(directives.contains(&"img-src 'self'"));
    assert_eq!(
        directives
            .iter()
            .filter(|directive| directive.starts_with("img-src "))
            .count(),
        1
    );
}

#[tokio::test]
async fn should_serve_the_logo_as_an_svg_image() {
    let response = router(crate::app::tests::new_for_test())
        .oneshot(
            Request::builder()
                .uri("/assets/dfcompanion-logo.svg")
                .header(header::HOST, HTTP_HOST)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()[header::CONTENT_TYPE], "image/svg+xml");
    let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    assert!(body.starts_with(b"<svg"));
}

#[tokio::test]
async fn should_serve_the_favicon_as_svg_and_ico() {
    let app = crate::app::tests::new_for_test();
    let response = router(app.clone())
        .oneshot(
            Request::builder()
                .uri("/assets/favicon.svg")
                .header(header::HOST, HTTP_HOST)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()[header::CONTENT_TYPE], "image/svg+xml");
    let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    assert!(body.starts_with(b"<svg"));
    let svg = std::str::from_utf8(&body).unwrap();
    assert!(svg.contains("viewBox=\"0 0 64 64\""));
    assert!(svg.contains("fill=\"#3a4750\""));

    let response = router(app)
        .oneshot(
            Request::builder()
                .uri("/assets/favicon.ico")
                .header(header::HOST, HTTP_HOST)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()[header::CONTENT_TYPE], "image/x-icon");
    let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    assert_eq!(&body[..6], &[0, 0, 1, 0, 4, 0]);
    for (index, expected) in [16u8, 24, 32, 48].into_iter().enumerate() {
        let entry = &body[6 + 16 * index..6 + 16 * (index + 1)];
        assert_eq!(entry[0], expected, "frame width");
        assert_eq!(entry[1], expected, "frame height");
        assert_eq!(entry[2], 0, "no palette");
        assert_eq!(entry[3], 0, "reserved");
        let bpp = u16::from_le_bytes([entry[6], entry[7]]);
        assert_eq!(bpp, 32, "frame bit depth");
        let size = u32::from_le_bytes(entry[8..12].try_into().unwrap()) as usize;
        let offset = u32::from_le_bytes(entry[12..16].try_into().unwrap()) as usize;
        let frame = &body[offset..offset + size];
        assert!(
            frame.starts_with(b"\x89PNG"),
            "frame {expected}px should be PNG"
        );
        let width = u32::from_be_bytes(frame[16..20].try_into().unwrap());
        let height = u32::from_be_bytes(frame[20..24].try_into().unwrap());
        assert_eq!((width, height), (u32::from(expected), u32::from(expected)));
    }
}

#[tokio::test]
async fn should_link_the_favicon_on_rendered_pages() {
    let app = crate::app::tests::new_for_test();
    for path in ["/", "/knowledge"] {
        let response = router(app.clone())
            .oneshot(
                Request::builder()
                    .uri(path)
                    .header(header::HOST, HTTP_HOST)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK, "{path}");
        let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        let html = String::from_utf8_lossy(&body);
        let ico = html
            .find("<link rel=\"icon\" type=\"image/x-icon\" href=\"/assets/favicon.ico\">")
            .unwrap_or_else(|| panic!("{path} should link the ico fallback"));
        let svg = html
            .find("<link rel=\"icon\" type=\"image/svg+xml\" href=\"/assets/favicon.svg\">")
            .unwrap_or_else(|| panic!("{path} should link the svg favicon"));
        assert!(
            ico < svg,
            "{path}: the ico fallback should precede the svg icon"
        );
    }
}

#[tokio::test]
async fn should_label_management_lists_without_redundant_saved_headings() {
    let app = crate::app::tests::new_for_test();
    for (path, title) in [
        ("/ai-configurations", "Model profiles"),
        ("/ai-providers", "Providers"),
        ("/ai-personas", "Personas"),
    ] {
        let response = router(app.clone())
            .oneshot(
                Request::builder()
                    .uri(path)
                    .header(header::HOST, HTTP_HOST)
                    .header("HX-Request", "true")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        let html = String::from_utf8_lossy(&body);
        assert!(html.contains(&format!(
            "<h2 id=\"management-heading\" tabindex=\"-1\">{title}</h2>"
        )));
        assert!(html.contains("aria-labelledby=\"management-heading\""));
        assert!(html.contains("data-management-apply"));
        if path == "/ai-providers" {
            assert!(html.contains("data-connection-method="));
            assert!(html.contains("data-connection-url="));
            assert!(html.contains("data-discovery-url="));
        }
    }
}

#[tokio::test]
async fn should_redirect_direct_management_visits_to_chat() {
    let app = crate::app::tests::new_for_test();
    for (path, expected) in [
        ("/ai-configurations", "/?manage=%2Fai-configurations"),
        ("/ai-personas", "/?manage=%2Fai-personas"),
        ("/ai-keys", "/?manage=%2Fai-keys"),
        ("/ai-providers", "/?manage=%2Fai-providers"),
    ] {
        let response = router(app.clone())
            .oneshot(
                Request::builder()
                    .uri(path)
                    .header(header::HOST, HTTP_HOST)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::SEE_OTHER, "{path}");
        assert_eq!(response.headers()[header::LOCATION], expected);
        assert_eq!(response.headers()[header::VARY], "HX-Request");
    }
}

#[tokio::test]
async fn should_not_expose_removed_management_fragments() {
    let app = crate::app::tests::new_for_test();
    for (method, path) in [
        ("GET", "/fragments/persona-selector"),
        ("POST", "/fragments/ai-providers"),
        ("GET", "/fragments/ai-providers/example"),
        ("DELETE", "/fragments/ai-providers/example"),
        ("GET", "/fragments/ai-providers/example/closed"),
        ("PUT", "/fragments/ai-providers/example/settings"),
        ("PUT", "/fragments/ai-providers/example/key"),
        ("DELETE", "/fragments/ai-providers/example/key"),
        ("GET", "/fragments/ai-configurations/new"),
        ("POST", "/fragments/ai-configurations/new"),
        ("GET", "/fragments/ai-configurations/new/closed"),
        ("GET", "/fragments/ai-configurations/example"),
        ("PUT", "/fragments/ai-configurations/example"),
        ("DELETE", "/fragments/ai-configurations/example"),
        ("GET", "/fragments/ai-configurations/example/closed"),
        ("POST", "/fragments/ai-configurations/example/shared-model"),
        ("GET", "/fragments/navigation/providers"),
        ("GET", "/fragments/navigation/personas"),
        ("POST", "/fragments/navigation/personas"),
        ("POST", "/settings/currency-symbol"),
    ] {
        let response = router(app.clone())
            .oneshot(
                Request::builder()
                    .method(method)
                    .uri(path)
                    .header(header::HOST, HTTP_HOST)
                    .header(header::ORIGIN, HTTP_ORIGIN)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::NOT_FOUND, "{method} {path}");
    }
}

#[tokio::test]
async fn should_show_effective_articles_when_live_loading_is_enabled() {
    let root = std::env::temp_dir().join(format!("dfcompanion-kb-web-{}", rand::random::<u64>()));
    let knowledge = crate::knowledge::KnowledgeBase::load(Some(root.clone())).unwrap();
    let bundled_title = knowledge.read("death-announcements").unwrap().title;
    std::fs::write(
        root.join("articles").join("death-announcements.md"),
        "+++\ntitle = \"External death reference\"\nsources = [\"Test source\"]\n+++\n\nReplacement content.\n",
    )
    .unwrap();
    std::fs::write(
        root.join("articles").join("external-reference.md"),
        "+++\ntitle = \"Additional reference\"\n+++\n\nAdditional content.\n",
    )
    .unwrap();
    assert!(knowledge.refresh().unwrap().is_empty());
    let mut app = crate::app::tests::new_for_test();
    Arc::get_mut(&mut app).unwrap().ai.knowledge = Arc::new(knowledge);

    let response = router(app)
        .oneshot(
            Request::builder()
                .uri("/knowledge")
                .header(header::HOST, HTTP_HOST)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let html = String::from_utf8(
        to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap()
            .to_vec(),
    )
    .unwrap();
    assert_eq!(html.matches("External death reference").count(), 1);
    assert!(html.contains("Replacement content."));
    assert!(html.contains("Additional reference"));
    assert!(!html.contains(&bundled_title));
    assert!(!html.contains("Start with <code>--research"));
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn should_explain_live_loading_when_it_is_disabled() {
    let app = crate::app::tests::new_for_test();
    let response = router(app)
        .oneshot(
            Request::builder()
                .uri("/knowledge")
                .header(header::HOST, HTTP_HOST)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let html = String::from_utf8(
        to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap()
            .to_vec(),
    )
    .unwrap();
    assert!(html.contains("Start with <code>--research"));
}

#[tokio::test]
async fn should_keep_the_accessible_add_button_after_saved_provider_drafts() {
    let app = crate::app::tests::new_for_test();
    let id = app
        .ai
        .configurations
        .create_provider(
            "Example",
            genai::adapter::AdapterKind::OpenAI,
            "https://example.com/",
        )
        .unwrap();
    let response = router(app)
        .oneshot(
            Request::builder()
                .uri("/ai-providers")
                .header(header::HOST, HTTP_HOST)
                .header("HX-Request", "true")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    let html = String::from_utf8_lossy(&body);
    let provider = html.find(&format!("id=\"provider-{id}\"")).unwrap();
    let add = html.find("data-management-add").unwrap();
    assert!(provider < add);
    assert!(html.contains("title=\"Add provider\""));
    assert!(html.contains("aria-label=\"Add provider\""));
    assert!(html.contains(">+</span> Add provider</button>"));
    assert!(!html.contains("hx-post=\"/fragments/ai-providers\""));
    assert!(!html.contains("name=\"original_method\""));
    assert!(!html.contains("name=\"original_url\""));
}

#[tokio::test]
async fn should_render_saved_provider_notes_in_the_provider_editor() {
    let app = crate::app::tests::new_for_test();
    let id = app
        .ai
        .configurations
        .create_provider(
            "Example",
            genai::adapter::AdapterKind::OpenAI,
            "https://example.com/",
        )
        .unwrap();
    let snapshot = app
        .ai
        .configurations
        .management_snapshot(crate::ai_config::ManagementKind::Providers)
        .unwrap();
    let crate::ai_config::ManagementRows::Providers(mut rows) = snapshot.rows else {
        panic!("wrong draft kind")
    };
    rows[0].notes = "Use <script> only for tests & keep notes.".to_owned();
    app.ai
        .configurations
        .apply_management(
            crate::ai_config::ManagementKind::Providers,
            crate::ai_config::ManagementDraft {
                baseline: snapshot.baseline,
                rows: crate::ai_config::ManagementRows::Providers(rows),
            },
        )
        .unwrap();
    let response = router(app)
        .oneshot(
            Request::builder()
                .uri("/ai-providers")
                .header(header::HOST, HTTP_HOST)
                .header("HX-Request", "true")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let html = String::from_utf8(
        to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap()
            .to_vec(),
    )
    .unwrap();
    assert!(html.contains(&format!("<label for=\"provider-notes-{id}\">Notes</label>")));
    assert!(html.contains(&format!(
        "<textarea id=\"provider-notes-{id}\" name=\"notes\" maxlength=\"4096\" rows=\"3\""
    )));
    assert!(html.contains(">Use &#60;script&#62; only for tests &#38; keep notes.</textarea>"));
    assert!(html.contains("id=\"provider-notes-new\""));
    assert!(!html.contains("<script> only for tests"));
}

#[tokio::test]
async fn should_open_global_settings_dialog_with_current_global_selections() {
    let app = crate::app::tests::new_for_test();
    let persona = app
        .ai
        .configurations
        .create_persona("Chronicler", "Record events.")
        .unwrap();
    app.ai
        .configurations
        .set_active_persona(Some(&persona))
        .unwrap();
    let provider = app
        .ai
        .configurations
        .create_provider(
            "Example",
            genai::adapter::AdapterKind::OpenAI,
            "https://example.com/",
        )
        .unwrap();
    let profile = crate::ai_config::tests::create_model_for_provider(
        &app.ai.configurations,
        &provider,
        "My Profile",
        "example-model",
    )
    .unwrap();
    app.ai.configurations.set_active(Some(&profile.id)).unwrap();
    app.settings.set_currency_symbol("£").unwrap();

    let response = router(app)
        .oneshot(
            Request::builder()
                .uri("/fragments/global-settings")
                .header(header::HOST, HTTP_HOST)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let html = String::from_utf8(
        to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap()
            .to_vec(),
    )
    .unwrap();
    let document = scraper::Html::parse_fragment(&html);
    let selected = |control: &str| {
        document
            .select(&scraper::Selector::parse(&format!("{control} option[selected]")).unwrap())
            .next()
            .unwrap()
            .value()
            .attr("value")
            .map(str::to_owned)
    };
    assert_eq!(
        selected("#global-persona").as_deref(),
        Some(persona.as_str())
    );
    assert_eq!(
        selected("#global-model").as_deref(),
        Some(profile.id.as_str())
    );
    assert_eq!(selected("#currency-symbol").as_deref(), Some("£"));
    assert!(document
        .select(
            &scraper::Selector::parse("#global-settings-form[action='/api/global-settings']")
                .unwrap()
        )
        .next()
        .is_some());
    assert!(html.contains("<label for=\"global-model\">Model</label>"));
    assert!(html.contains("<label for=\"global-persona\">Default persona</label>"));
    assert!(html.contains("<label for=\"currency-symbol\">Currency</label>"));
}

#[tokio::test]
async fn should_present_management_lists_and_dropdown_lists_alphabetically() {
    let app = crate::app::tests::new_for_test();
    let zeta = app
        .ai
        .configurations
        .create_provider(
            "Zeta",
            genai::adapter::AdapterKind::OpenAI,
            "https://zeta.example/",
        )
        .unwrap();
    let alpha = app
        .ai
        .configurations
        .create_provider(
            "alpha",
            genai::adapter::AdapterKind::OpenAI,
            "https://alpha.example/",
        )
        .unwrap();
    let beta = app
        .ai
        .configurations
        .create_provider(
            "Beta",
            genai::adapter::AdapterKind::OpenAI,
            "https://beta.example/",
        )
        .unwrap();
    let zeta_profile = crate::ai_config::tests::create_model_for_provider(
        &app.ai.configurations,
        &zeta,
        "Zeta profile",
        "model",
    )
    .unwrap();
    let alpha_profile = crate::ai_config::tests::create_model_for_provider(
        &app.ai.configurations,
        &alpha,
        "alpha profile",
        "model",
    )
    .unwrap();
    let beta_profile = crate::ai_config::tests::create_model_for_provider(
        &app.ai.configurations,
        &beta,
        "Beta profile",
        "model",
    )
    .unwrap();
    let zeta_persona = app
        .ai
        .configurations
        .create_persona("Zeta Persona", "Instructions")
        .unwrap();
    let alpha_persona = app
        .ai
        .configurations
        .create_persona("alpha Persona", "Instructions")
        .unwrap();
    let beta_persona = app
        .ai
        .configurations
        .create_persona("Beta Persona", "Instructions")
        .unwrap();

    async fn fetch(app: &Arc<CompanionApp>, uri: &str, htmx: bool) -> String {
        let mut request = Request::builder().uri(uri).header(header::HOST, HTTP_HOST);
        if htmx {
            request = request.header("HX-Request", "true");
        }
        let response = router(app.clone())
            .oneshot(request.body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK, "{uri}");
        String::from_utf8(
            to_bytes(response.into_body(), usize::MAX)
                .await
                .unwrap()
                .to_vec(),
        )
        .unwrap()
    }

    fn row_names(html: &str) -> Vec<String> {
        let document = scraper::Html::parse_fragment(html);
        let selector =
            scraper::Selector::parse(".management-rows > article.management-row").unwrap();
        let label = scraper::Selector::parse("[data-row-label]").unwrap();
        document
            .select(&selector)
            .filter(|row| !row.value().attr("data-id").unwrap_or("").is_empty())
            .map(|row| row.select(&label).next().unwrap().text().collect())
            .collect()
    }

    fn option_values(html: &str, selector: &str) -> Vec<String> {
        let document = scraper::Html::parse_fragment(html);
        document
            .select(&scraper::Selector::parse(selector).unwrap())
            .map(|option| option.value().attr("value").unwrap_or("").to_owned())
            .collect()
    }

    let providers_html = fetch(&app, "/ai-providers", true).await;
    assert_eq!(row_names(&providers_html), ["alpha", "Beta", "Zeta"]);
    let preset_values = option_values(&providers_html, "#draft-provider-preset option");
    assert_eq!(preset_values.first().map(String::as_str), Some("custom"));
    let preset_names = crate::ai_providers::built_in_provider_presets()
        .unwrap()
        .into_iter()
        .map(|preset| preset.name)
        .collect::<Vec<_>>();
    assert_eq!(preset_values[1..], preset_names[..]);

    let models_html = fetch(&app, "/ai-configurations", true).await;
    assert_eq!(
        row_names(&models_html),
        ["alpha profile", "Beta profile", "Zeta profile"]
    );
    let provider_options = option_values(&models_html, "#new-model-provider option");
    assert_eq!(
        provider_options,
        ["", alpha.as_str(), beta.as_str(), zeta.as_str()]
    );

    let personas_html = fetch(&app, "/ai-personas", true).await;
    assert_eq!(
        row_names(&personas_html),
        ["alpha Persona", "Beta Persona", "Zeta Persona"]
    );

    let global_html = fetch(&app, "/fragments/global-settings", false).await;
    let global_personas = option_values(&global_html, "#global-persona option");
    assert_eq!(
        global_personas,
        [
            "builtin-default",
            alpha_persona.as_str(),
            beta_persona.as_str(),
            zeta_persona.as_str()
        ]
    );
    let global_models = option_values(&global_html, "#global-model option");
    assert_eq!(
        global_models,
        [
            "",
            alpha_profile.id.as_str(),
            beta_profile.id.as_str(),
            zeta_profile.id.as_str()
        ]
    );
}

#[tokio::test]
async fn should_show_fortress_persona_choices_without_changing_the_global_default() {
    let app = crate::app::tests::new_for_test();
    app.update_lifecycle(true, true, Some("Test fortress".into()), Some("a".into()));
    let response = router(app.clone())
        .oneshot(
            Request::builder()
                .uri("/fragments/navigation/fortress-personas")
                .header(header::HOST, HTTP_HOST)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let html = String::from_utf8(
        to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap()
            .to_vec(),
    )
    .unwrap();
    assert!(html.contains("aria-label=\"Selected\">✓</span> Use global Persona"));
    assert!(html.contains("hx-post=\"/fragments/ai-personas/fortress\""));
    assert!(!html.contains("hx-post=\"/fragments/navigation/personas\""));
}

#[tokio::test]
async fn should_not_offer_fortress_persona_choices_without_a_loaded_fortress() {
    let app = crate::app::tests::new_for_test();
    let response = router(app)
        .oneshot(
            Request::builder()
                .uri("/fragments/navigation/fortress-personas")
                .header(header::HOST, HTTP_HOST)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::CONFLICT);
    let html = String::from_utf8(
        to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap()
            .to_vec(),
    )
    .unwrap();
    assert!(html.contains("Load a fortress"));
    assert!(!html.contains("hx-post="));
}

#[tokio::test]
async fn should_keep_fortress_persona_menu_open_when_selection_is_invalid() {
    let app = crate::app::tests::new_for_test();
    app.update_lifecycle(true, true, Some("Test fortress".into()), Some("a".into()));
    let response = router(app.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/fragments/ai-personas/fortress")
                .header(header::HOST, HTTP_HOST)
                .header(header::ORIGIN, HTTP_ORIGIN)
                .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
                .body(Body::from("id=missing&session_id=a"))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    let html = String::from_utf8(
        to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap()
            .to_vec(),
    )
    .unwrap();
    assert!(html.contains("Choose an existing Persona."));
    assert!(html.contains("Use global Persona"));
    assert!(!html.contains("<hx-partial"));
}

#[tokio::test]
async fn should_reject_fortress_persona_selection_from_an_old_session() {
    let app = crate::app::tests::new_for_test();
    app.update_lifecycle(true, true, Some("New fortress".into()), Some("b".into()));
    let response = router(app)
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/fragments/ai-personas/fortress")
                .header(header::HOST, HTTP_HOST)
                .header(header::ORIGIN, HTTP_ORIGIN)
                .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
                .body(Body::from("id=&session_id=a"))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    assert!(String::from_utf8_lossy(&body).contains("fortress changed"));
}

#[test]
fn should_reserve_none_for_the_builtin_persona() {
    let app = crate::app::tests::new_for_test();
    assert!(app
        .ai
        .configurations
        .create_persona("none", "Custom instructions")
        .is_err());
    assert!(app
        .ai
        .configurations
        .create_persona("Default", "Custom instructions")
        .is_ok());
}

#[tokio::test]
async fn should_link_settings_menu_directly_to_management_views_and_global_settings() {
    let response = router(crate::app::tests::new_for_test())
        .oneshot(
            Request::builder()
                .uri("/")
                .header(header::HOST, HTTP_HOST)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let html = String::from_utf8(
        to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap()
            .to_vec(),
    )
    .unwrap();
    let document = scraper::Html::parse_document(&html);
    let select = |selector: &str| scraper::Selector::parse(selector).unwrap();
    let settings = document
        .select(&select("#settings-menu .navigation-popup"))
        .next()
        .expect("settings menu should exist");
    let settings_html = settings.html();
    for link in [
        "<a href=\"/ai-personas\">Personas…</a>",
        "<a href=\"/ai-configurations\">Model profiles…</a>",
        "<a href=\"/ai-providers\">Providers…</a>",
        "<a href=\"/ai-keys\">API keys…</a>",
    ] {
        assert!(settings_html.contains(link), "{link}");
    }
    assert_eq!(
        document
            .select(&select(
                "#global-settings-trigger[aria-haspopup=dialog][hx-get='/fragments/global-settings']"
            ))
            .count(),
        1
    );
    for removed in [
        "#navigation-persona-trigger",
        "#navigation-model-trigger",
        "#navigation-provider-trigger",
        "#navigation-provider-popover",
        "#currency-form",
    ] {
        assert_eq!(document.select(&select(removed)).count(), 0, "{removed}");
    }
    let view = document
        .select(&select(".navigation-menu > summary"))
        .map(|summary| summary.text().collect::<String>())
        .collect::<Vec<_>>();
    assert_eq!(view, ["View", "Settings", "Tools", "Help"]);
    let view_menu = document
        .select(&select(".navigation-menu .navigation-ai"))
        .next()
        .expect("view menu should exist");
    let view_html = view_menu.html();
    assert!(view_html.contains("id=\"theme-form\""));
    assert!(view_html.contains("id=\"chat-focus-form\""));
    assert!(!view_html.contains("fortress-settings-trigger"));
    assert!(!html.contains("currency-form"));
    assert!(html.contains("id=\"global-settings-popover\""));
    assert!(html.contains("Loading global settings..."));
}

#[tokio::test]
async fn should_select_model_from_navigation_and_update_the_quick_selector() {
    let app = crate::app::tests::new_for_test();
    let provider = app
        .ai
        .configurations
        .create_provider(
            "Example",
            genai::adapter::AdapterKind::OpenAI,
            "https://example.com/",
        )
        .unwrap();
    let profile = crate::ai_config::tests::create_model_for_provider(
        &app.ai.configurations,
        &provider,
        "My Profile",
        "example-model",
    )
    .unwrap();
    let response = router(app.clone())
        .oneshot(
            Request::builder()
                .method("PUT")
                .uri("/fragments/navigation/models")
                .header(header::HOST, HTTP_HOST)
                .header(header::ORIGIN, HTTP_ORIGIN)
                .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
                .body(Body::from(format!("id={}", profile.id)))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let html = String::from_utf8(
        to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap()
            .to_vec(),
    )
    .unwrap();
    assert!(html.contains("aria-label=\"Selected\">✓</span> My Profile"));
    assert!(html.contains("hx-target=\"#active-configuration\""));
    assert_eq!(
        app.ai.configurations.list().unwrap().1.as_deref(),
        Some(profile.id.as_str())
    );
}

#[tokio::test]
async fn should_reject_model_discovery_for_an_unsaved_connection() {
    let app = crate::app::tests::new_for_test();
    let first = app
        .ai
        .configurations
        .create(
            "First",
            genai::adapter::AdapterKind::OpenAI,
            "first-model",
            "https://api.openai.com/v1/",
            "Answer carefully.",
        )
        .unwrap();
    let response = router(app)
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!("/fragments/ai-configurations/{}/models", first.id))
                .header(header::HOST, HTTP_HOST)
                .header(header::ORIGIN, HTTP_ORIGIN)
                .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
                .body(Body::from(
                    "interaction_method=OpenAI&url=https%3A%2F%2Fexample.com%2F",
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    let html = String::from_utf8(
        to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap()
            .to_vec(),
    )
    .unwrap();
    assert!(html.contains("saved connection differs"));
}

#[tokio::test]
async fn should_discover_openai_models_for_an_anthropic_chat_provider() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let routes = Router::new().route(
            "/v1/models",
            get(|| async { axum::Json(serde_json::json!({"data": [{"id": "deepseek-test"}]})) }),
        );
        axum::serve(listener, routes).await.unwrap();
    });
    let app = crate::app::tests::new_for_test();
    let profile = app
        .ai
        .configurations
        .create(
            "DeepSeek",
            genai::adapter::AdapterKind::Anthropic,
            "deepseek-test",
            &format!("http://{address}/anthropic"),
            "Answer carefully.",
        )
        .unwrap();
    let provider_id = app.ai.configurations.list_providers().unwrap()[0]
        .id
        .clone();
    let discovery_url = format!("http://{address}/v1/models");
    crate::ai_config::tests::set_provider_discovery_override(
        &app.ai.configurations,
        &provider_id,
        &discovery_url,
        Some(genai::adapter::AdapterKind::OpenAI),
        false,
        true,
        None,
    )
    .unwrap();
    let response = router(app.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!(
                    "/fragments/ai-configurations/{}/models",
                    profile.id
                ))
                .header(header::HOST, HTTP_HOST)
                .header(header::ORIGIN, HTTP_ORIGIN)
                .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
                .body(Body::from(format!(
                    "interaction_method=Anthropic&url=http%3A%2F%2F{address}%2Fanthropic"
                )))
                .unwrap(),
        )
        .await
        .unwrap();
    server.abort();
    let html = String::from_utf8(
        to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap()
            .to_vec(),
    )
    .unwrap();
    assert!(html.contains("deepseek-test"));
    assert_eq!(
        app.ai
            .configurations
            .try_get(&profile.id)
            .unwrap()
            .unwrap()
            .url,
        profile.url
    );
}

#[tokio::test]
async fn should_reject_chat_without_returning_a_clear_swap_when_companion_is_paused() {
    let app = crate::app::tests::new_for_test();
    app.set_paused(true);
    let response = router(app.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/chat")
                .header(header::HOST, HTTP_HOST)
                .header(header::ORIGIN, HTTP_ORIGIN)
                .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
                .body(Body::from("message=keep+this"))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::CONFLICT);
    let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    let html = String::from_utf8(body.to_vec()).unwrap();
    assert!(html.contains("paused"));
    assert!(!html.contains("hx-partial"));
    assert_eq!(crate::app::tests::test_pending_event_count(&app), 0);
}

fn chat_request(message: &str) -> Request<Body> {
    Request::builder()
        .method("POST")
        .uri("/chat")
        .header(header::HOST, HTTP_HOST)
        .header(header::ORIGIN, HTTP_ORIGIN)
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .body(Body::from(
            url::form_urlencoded::Serializer::new(String::new())
                .append_pair("message", message)
                .finish(),
        ))
        .unwrap()
}

#[tokio::test]
async fn should_preserve_a_prompt_in_the_editor_and_pause_when_the_budget_is_exhausted() {
    let app = crate::app::tests::new_for_test();
    let profile = crate::app::tests::create_profile_with_pricing(
        &app,
        "Priced",
        crate::app::tests::complete_pricing(),
    );
    app.ai.configurations.set_active(Some(&profile.id)).unwrap();
    crate::app::tests::enable_budget(&app, 2.0, 2.0);
    let mut dialogs = app.subscribe_budget_dialog();

    let response = router(app.clone())
        .oneshot(chat_request("keep this text"))
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::CONFLICT);
    let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    let html = String::from_utf8(body.to_vec()).unwrap();
    assert!(!html.contains("hx-swap-oob"), "editor must not be cleared");
    assert!(html.contains("spending") || html.contains("limit"));
    assert_eq!(crate::app::tests::test_pending_event_count(&app), 0);
    assert!(app.is_paused() && app.is_budget_paused());
    assert!(matches!(
        dialogs.try_recv(),
        Ok(BudgetDialogEvent::Violation(
            crate::budget::BudgetViolation::LimitReached { .. }
        ))
    ));
}

#[tokio::test]
async fn should_auto_unpause_when_submitting_after_the_budget_was_resolved() {
    let app = crate::app::tests::new_for_test();
    let profile = crate::app::tests::create_profile_with_pricing(
        &app,
        "Unpriced",
        crate::ai_config::ModelPricing::default(),
    );
    app.ai.configurations.set_active(Some(&profile.id)).unwrap();
    crate::app::tests::enable_budget(&app, 2.0, 2.0);
    app.enforce_budget_policy();
    assert!(app.is_paused() && app.is_budget_paused());
    app.settings.set_budget_enforcement_enabled(false).unwrap();

    let response = router(app.clone())
        .oneshot(chat_request("continue"))
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::OK);
    assert!(!app.is_paused());
    assert_eq!(crate::app::tests::test_pending_event_count(&app), 1);
}

fn exhausted_budget_app() -> (Arc<CompanionApp>, std::path::PathBuf) {
    let path = std::env::temp_dir().join(format!(
        "dfcompanion-web-budget-{}/dfcompanion-budget.json",
        rand::random::<u64>()
    ));
    let app = crate::app::tests::new_for_test();
    app.use_budget_file_for_test(path.clone()).unwrap();
    let profile = crate::app::tests::create_profile_with_pricing(
        &app,
        "Priced",
        crate::app::tests::complete_pricing(),
    );
    app.ai.configurations.set_active(Some(&profile.id)).unwrap();
    app.settings.set_budget_enforcement_enabled(true).unwrap();
    app.settings.set_spending_limit(2.0).unwrap();
    (app, path)
}

fn budget_dialog_request(body: &str) -> Request<Body> {
    Request::builder()
        .method("POST")
        .uri("/api/budget")
        .header(header::HOST, HTTP_HOST)
        .header(header::ORIGIN, HTTP_ORIGIN)
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .body(Body::from(body.to_owned()))
        .unwrap()
}

#[tokio::test]
async fn should_save_budget_dialog_values_with_ok_without_resuming_processing() {
    let (app, path) = exhausted_budget_app();
    app.record_budget_spend(2.0).await.unwrap();
    app.enforce_budget_policy();
    assert!(app.is_paused() && app.is_budget_paused());

    let response = router(app.clone())
        .oneshot(budget_dialog_request(
            "mode=exhausted&action=ok&expenditure=0.25&spending_limit=7.5",
        ))
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::NO_CONTENT);
    assert_eq!(
        response.headers().get("hx-trigger").unwrap(),
        "budget-dialog-close"
    );
    assert_eq!(app.settings.spending_limit().unwrap(), 7.5);
    assert_eq!(app.budget_status().expenditure, 0.25);
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&std::fs::read(&path).unwrap()).unwrap()
            ["expenditure"],
        0.25
    );
    assert!(app.is_paused() && app.is_budget_paused());
    std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
}

#[tokio::test]
async fn should_unpause_after_continue_saves_budget_dialog_values() {
    let (app, path) = exhausted_budget_app();
    app.record_budget_spend(2.0).await.unwrap();
    app.enforce_budget_policy();
    assert!(app.is_paused() && app.is_budget_paused());

    let response = router(app.clone())
        .oneshot(budget_dialog_request(
            "mode=exhausted&action=continue&expenditure=0.25&spending_limit=7.5",
        ))
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::NO_CONTENT);
    assert_eq!(
        response.headers().get("hx-trigger").unwrap(),
        "budget-dialog-close"
    );
    assert_eq!(app.settings.spending_limit().unwrap(), 7.5);
    assert_eq!(app.budget_status().expenditure, 0.25);
    assert!(!app.is_paused());
    std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
}

#[tokio::test]
async fn should_keep_budget_dialog_open_and_report_errors_when_saving_fails() {
    let (app, path) = exhausted_budget_app();
    app.record_budget_spend(2.0).await.unwrap();
    app.enforce_budget_policy();
    assert!(app.is_paused());

    let response = router(app.clone())
        .oneshot(budget_dialog_request(
            "mode=exhausted&action=ok&expenditure=0.25&spending_limit=0",
        ))
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    let html = String::from_utf8(body.to_vec()).unwrap();
    assert!(html.contains("Spending limit must be a positive number."));
    assert!(html.contains("value=\"0.25\""));
    assert!(html.contains("value=\"0\""));
    assert!(html.contains("id=\"budget-dialog-form\""));
    assert_eq!(app.settings.spending_limit().unwrap(), 2.0);
    assert_eq!(app.budget_status().expenditure, 2.0);
    assert!(app.is_paused());
    std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
}

#[tokio::test]
async fn should_render_spending_limit_dialog_with_shared_card_and_compact_actions() {
    let (app, path) = exhausted_budget_app();
    app.record_budget_spend(2.0).await.unwrap();
    app.enforce_budget_policy();
    let response = router(app.clone())
        .oneshot(
            Request::builder()
                .uri("/")
                .header(header::HOST, HTTP_HOST)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    let html = String::from_utf8(body.to_vec()).unwrap();
    assert!(html.contains("class=\"budget-safeguard-card\""));
    assert!(html.contains("Global spending safeguard"));
    assert!(html.contains("class=\"budget-safeguard-number\""));
    assert!(html.contains("data-saved-expenditure=\"2\""));
    assert!(html.contains("data-saved-spending-limit=\"2\""));
    assert!(html.contains(">Cancel</button>"));
    assert!(html.contains("data-budget-continue disabled>Continue</button>"));
    assert!(html.contains(">OK</button>"));
    assert!(!html.contains(">Save budget</button>"));
    assert!(!html.contains("id=\"budget-pause-game\""));

    let global_response = router(app.clone())
        .oneshot(
            Request::builder()
                .uri("/fragments/global-settings")
                .header(header::HOST, HTTP_HOST)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let global_html = to_bytes(global_response.into_body(), usize::MAX)
        .await
        .unwrap();
    let global_html = String::from_utf8(global_html.to_vec()).unwrap();
    assert!(global_html.contains("class=\"budget-safeguard-card\""));
    assert!(global_html.contains("Global spending safeguard"));
    assert!(global_html.contains("id=\"budget-enforcement-enabled\""));
    assert!(global_html.contains("id=\"budget-pause-game\""));
    std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
}

#[tokio::test]
async fn should_reset_cumulative_expenditure_immediately_without_resuming() {
    let (app, path) = exhausted_budget_app();
    app.record_budget_spend(2.0).await.unwrap();
    app.enforce_budget_policy();
    assert!(app.is_paused() && app.is_budget_paused());

    let response = router(app.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/budget/reset")
                .header(header::HOST, HTTP_HOST)
                .header(header::ORIGIN, HTTP_ORIGIN)
                .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
                .body(Body::from("budget_context=dialog"))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    let html = String::from_utf8(body.to_vec()).unwrap();
    assert!(html.contains("id=\"budget-dialog-expenditure\""));
    assert!(html.contains("data-budget-reset"));
    assert_eq!(app.budget_status().expenditure, 0.0);
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&std::fs::read(&path).unwrap()).unwrap()
            ["expenditure"],
        0.0
    );
    assert!(
        app.is_paused() && app.is_budget_paused(),
        "resetting alone must not resume processing"
    );
    std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
}

#[tokio::test]
async fn should_reject_budget_reset_without_a_local_origin() {
    let (app, path) = exhausted_budget_app();
    app.record_budget_spend(2.0).await.unwrap();
    let response = router(app.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/budget/reset")
                .header(header::HOST, HTTP_HOST)
                .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
                .body(Body::from("budget_context=dialog"))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    assert_eq!(app.budget_status().expenditure, 2.0);
    std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
}

#[tokio::test]
async fn should_keep_processing_paused_when_enforcement_is_disabled_from_the_pricing_dialog() {
    let app = crate::app::tests::new_for_test();
    let profile = crate::app::tests::create_profile_with_pricing(
        &app,
        "Unpriced",
        crate::ai_config::ModelPricing::default(),
    );
    app.ai.configurations.set_active(Some(&profile.id)).unwrap();
    crate::app::tests::enable_budget(&app, 2.0, 0.0);
    app.enforce_budget_policy();
    assert!(app.is_paused() && app.is_budget_paused());

    let response = router(app.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/budget/disable-enforcement")
                .header(header::HOST, HTTP_HOST)
                .header(header::ORIGIN, HTTP_ORIGIN)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::OK);
    let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    let html = String::from_utf8(body.to_vec()).unwrap();
    assert!(html.contains("disabled"));
    assert!(!app.settings.budget_enforcement_enabled().unwrap());
    assert!(app.is_paused() && app.is_budget_paused());
}

#[tokio::test]
async fn should_edit_budget_fields_in_global_settings_and_reject_invalid_limits() {
    let app = crate::app::tests::new_for_test();
    let body = |enabled: bool, limit: &str, action: &str| {
        let mut serializer = url::form_urlencoded::Serializer::new(String::new());
        serializer
            .append_pair("currency_symbol", "$")
            .append_pair("persona_id", "builtin-default")
            .append_pair("model_id", "")
            .append_pair("action", action)
            .append_pair("budget_settings_present", "1")
            .append_pair("budget_original_expenditure", "0");
        if enabled {
            serializer.append_pair("budget_enforcement_enabled", "true");
        }
        serializer
            .append_pair("spending_limit", limit)
            .append_pair("expenditure", "0")
            .finish()
    };
    let response = router(app.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/global-settings")
                .header(header::HOST, HTTP_HOST)
                .header(header::ORIGIN, HTTP_ORIGIN)
                .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
                .body(Body::from(body(true, "0", "apply")))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    assert!(!app.settings.budget_enforcement_enabled().unwrap());

    let response = router(app.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/global-settings")
                .header(header::HOST, HTTP_HOST)
                .header(header::ORIGIN, HTTP_ORIGIN)
                .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
                .body(Body::from(body(true, "7.5", "apply")))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let response_body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    let html = String::from_utf8(response_body.to_vec()).unwrap();
    assert!(html.contains("$0.000 / $7.50"));
    assert!(app.settings.budget_enforcement_enabled().unwrap());
    assert_eq!(app.settings.spending_limit().unwrap(), 7.5);

    let response = router(app.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/global-settings")
                .header(header::HOST, HTTP_HOST)
                .header(header::ORIGIN, HTTP_ORIGIN)
                .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
                .body(Body::from(body(false, "2", "apply")))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    let html = String::from_utf8(body.to_vec()).unwrap();
    assert!(html.contains("$0.000"));
    assert!(!html.contains("/ $2.00"));
    assert!(!app.settings.budget_enforcement_enabled().unwrap());
    assert_eq!(app.settings.spending_limit().unwrap(), 2.0);
}

#[tokio::test]
async fn should_save_the_optional_game_pause_for_spending_safeguard() {
    let app = crate::app::tests::new_for_test();
    let request = |pause_game: bool| {
        let mut serializer = url::form_urlencoded::Serializer::new(String::new());
        serializer
            .append_pair("currency_symbol", "$")
            .append_pair("persona_id", "builtin-default")
            .append_pair("model_id", "")
            .append_pair("action", "apply")
            .append_pair("budget_settings_present", "1")
            .append_pair("budget_enforcement_enabled", "true")
            .append_pair("budget_original_expenditure", "0")
            .append_pair("spending_limit", "2")
            .append_pair("expenditure", "0");
        if pause_game {
            serializer.append_pair("pause_game_on_budget_violation", "true");
        }
        Request::builder()
            .method("POST")
            .uri("/api/global-settings")
            .header(header::HOST, HTTP_HOST)
            .header(header::ORIGIN, HTTP_ORIGIN)
            .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
            .body(Body::from(serializer.finish()))
            .unwrap()
    };

    let response = router(app.clone()).oneshot(request(true)).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let html = String::from_utf8(
        to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap()
            .to_vec(),
    )
    .unwrap();
    assert!(html.contains("data-saved-pause-game=\"true\""));
    assert!(html.contains("id=\"budget-pause-game\""));
    assert!(html.contains("name=\"pause_game_on_budget_violation\""));
    assert!(app.settings.pause_game_on_budget_violation().unwrap());

    let response = router(app.clone()).oneshot(request(false)).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert!(!app.settings.pause_game_on_budget_violation().unwrap());
}

#[tokio::test]
async fn should_warn_when_global_settings_disable_enforcement_with_automatic_prompting() {
    let app = crate::app::tests::new_for_test();
    app.settings.set_budget_enforcement_enabled(true).unwrap();
    app.update_lifecycle(true, true, Some("Fortress".into()), Some("a".into()));
    app.apply_checkin_settings_for_test(
        "a",
        crate::game_state::CheckinSettings {
            interval: Some(1200),
            revision: 1,
            event_turns: true,
            event_revision: 1,
        },
    );
    let mut warnings = app.subscribe_budget_warning();
    assert!(warnings.try_recv().is_err());

    let response = router(app.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/global-settings")
                .header(header::HOST, HTTP_HOST)
                .header(header::ORIGIN, HTTP_ORIGIN)
                .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
                .body(Body::from(
                    "currency_symbol=%24&persona_id=builtin-default&model_id=&action=apply&budget_settings_present=1&budget_original_expenditure=0&spending_limit=2&expenditure=0",
                ))
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::OK);
    assert!(!app.settings.budget_enforcement_enabled().unwrap());
    assert!(warnings.try_recv().is_ok());
    assert!(!app.is_paused());
}

#[tokio::test]
async fn should_show_budget_fields_in_global_settings() {
    let app = crate::app::tests::new_for_test();
    app.settings.set_spending_limit(9.25).unwrap();
    let response = router(app.clone())
        .oneshot(
            Request::builder()
                .uri("/fragments/global-settings")
                .header(header::HOST, HTTP_HOST)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    let html = String::from_utf8(body.to_vec()).unwrap();
    assert!(html.contains("id=\"budget-enforcement-enabled\""));
    assert!(html.contains(
        "<input id=\"budget-pause-game\" type=\"checkbox\" name=\"pause_game_on_budget_violation\" value=\"true\">"
    ));
    assert!(html.contains("Pause Dwarf Fortress when the spending safeguard triggers"));
    assert!(html.contains("id=\"budget-spending-limit\""));
    assert!(html.contains("id=\"budget-expenditure\""));
    assert!(html.contains("value=\"9.25\""));
    assert!(html.contains("renewable"));
    assert!(html.contains("actual provider charges may differ"));
}

#[tokio::test]
async fn should_require_local_origin_and_update_control_stream_when_toggling_pause() {
    let app = crate::app::tests::new_for_test();
    let service = router(app.clone());
    let stream = service
        .clone()
        .oneshot(
            Request::builder()
                .uri("/ui-events")
                .header(header::HOST, HTTP_HOST)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let mut events = stream.into_body().into_data_stream();
    let initial = next_event_containing(&mut events, "Pause companion").await;
    assert!(initial.contains("id=\"chat-state\""));
    let request = |origin: Option<&str>| {
        let mut builder = Request::builder()
            .method("PUT")
            .uri("/api/companion-pause")
            .header(header::HOST, HTTP_HOST)
            .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded");
        if let Some(origin) = origin {
            builder = builder.header(header::ORIGIN, origin);
        }
        builder.body(Body::from("paused=true")).unwrap()
    };
    assert_eq!(
        service
            .clone()
            .oneshot(request(None))
            .await
            .unwrap()
            .status(),
        StatusCode::FORBIDDEN
    );
    assert!(!app.is_paused());
    assert_eq!(
        service
            .oneshot(request(Some(HTTP_ORIGIN)))
            .await
            .unwrap()
            .status(),
        StatusCode::NO_CONTENT
    );
    let html = next_event_containing(&mut events, "Resume companion").await;
    assert!(html.contains("Resume companion"));
    assert!(html.contains("id=\"chat-actions\""));
    assert!(html.contains(">Paused</span>"));
}

#[tokio::test]
async fn should_update_persona_selector_when_fortress_loads() {
    let app = crate::app::tests::new_for_test();
    let response = router(app.clone())
        .oneshot(
            Request::builder()
                .uri("/ui-events")
                .header(header::HOST, HTTP_HOST)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let mut events = response.into_body().into_data_stream();
    let first = next_event_containing(&mut events, "fortress not loaded").await;
    assert!(first.contains("id=\"lifecycle-state\""));
    app.update_lifecycle(
        true,
        true,
        Some("Test fortress".into()),
        Some("session".into()),
    );
    let html = next_event_containing(&mut events, "Test fortress").await;
    assert!(html.contains("hx-swap-oob=\"innerHTML\""));
    assert!(html.contains("popovertarget=\"navigation-persona-popover\""));
    assert!(html.contains("/fragments/navigation/fortress-personas"));
}

#[tokio::test]
async fn should_not_expose_the_removed_chat_clear_endpoint() {
    let app = crate::app::tests::new_for_test();
    let response = router(app.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/chat/clear")
                .header(header::HOST, HTTP_HOST)
                .header(header::ORIGIN, HTTP_ORIGIN)
                .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
                .body(Body::from("target=all&session_id=session-1"))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
    assert_eq!(crate::app::tests::test_pending_event_count(&app), 0);
}

#[tokio::test]
async fn should_show_help_in_chat_when_using_either_alias() {
    let app = crate::app::tests::new_for_test();
    let service = router(app.clone());
    for message in ["%2Fhelp", "%2F%3F"] {
        let response = service
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/chat")
                    .header(header::HOST, HTTP_HOST)
                    .header(header::ORIGIN, HTTP_ORIGIN)
                    .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
                    .body(Body::from(format!("message={message}")))
                    .unwrap(),
            )
            .await
            .unwrap();
        let html = String::from_utf8(
            to_bytes(response.into_body(), usize::MAX)
                .await
                .unwrap()
                .to_vec(),
        )
        .unwrap();
        assert!(html.contains("/remember"));
        assert!(!html.contains("/clear-"));
    }
    assert_eq!(crate::app::tests::test_pending_event_count(&app), 0);
}

#[tokio::test]
async fn should_show_tool_listings_as_help_output_without_queueing() {
    let app = crate::app::tests::new_for_test();
    let service = router(app.clone());
    for (message, expected) in [
        ("%2Fhelp+tools", "Available tools"),
        ("%2Fhelp+tool+tool_help", "Get detailed semantics"),
        ("%2Fhelp+tool+nonexistent", "Unknown tool"),
    ] {
        let response = service
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/chat")
                    .header(header::HOST, HTTP_HOST)
                    .header(header::ORIGIN, HTTP_ORIGIN)
                    .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
                    .body(Body::from(format!("message={message}")))
                    .unwrap(),
            )
            .await
            .unwrap();
        let html = String::from_utf8(
            to_bytes(response.into_body(), usize::MAX)
                .await
                .unwrap()
                .to_vec(),
        )
        .unwrap();
        assert!(html.contains(expected), "{message}: {html}");
    }
    assert_eq!(crate::app::tests::test_pending_event_count(&app), 0);
}

#[tokio::test]
async fn should_accept_help_and_queue_commands_while_paused() {
    let app = crate::app::tests::new_for_test();
    app.set_paused(true);
    let service = router(app.clone());
    for (message, expected) in [
        ("%2Fhelp", "Command output"),
        ("%2Fnotes", "Message queued."),
    ] {
        let response = service
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/chat")
                    .header(header::HOST, HTTP_HOST)
                    .header(header::ORIGIN, HTTP_ORIGIN)
                    .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
                    .body(Body::from(format!("message={message}")))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let html = String::from_utf8(
            to_bytes(response.into_body(), usize::MAX)
                .await
                .unwrap()
                .to_vec(),
        )
        .unwrap();
        assert!(html.contains(expected), "{html}");
    }
    assert_eq!(crate::app::tests::test_pending_event_count(&app), 1);
}

#[tokio::test]
async fn should_preserve_help_for_other_chat_and_clear_only_on_help_clear() {
    let service = router(crate::app::tests::new_for_test());
    for (message, should_clear) in [
        ("%2Fhelp", false),
        ("hello", false),
        ("%2Fnotes", false),
        ("%2Fhelp+clear", true),
    ] {
        let response = service
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/chat")
                    .header(header::HOST, HTTP_HOST)
                    .header(header::ORIGIN, HTTP_ORIGIN)
                    .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
                    .body(Body::from(format!("message={message}")))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let html = String::from_utf8(
            to_bytes(response.into_body(), usize::MAX)
                .await
                .unwrap()
                .to_vec(),
        )
        .unwrap();
        assert_eq!(
            html.contains("<div id=\"command-output\" hx-swap-oob=\"outerHTML\"></div>"),
            should_clear,
            "{message}: {html}"
        );
        if message == "hello" || message == "%2Fnotes" {
            assert!(!html.contains("id=\"command-output\""), "{message}: {html}");
        }
    }
}

#[tokio::test]
async fn should_show_the_command_in_collapsible_output_when_help_is_requested() {
    let app = crate::app::tests::new_for_test();
    let response = router(app)
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/chat")
                .header(header::HOST, HTTP_HOST)
                .header(header::ORIGIN, HTTP_ORIGIN)
                .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
                .body(Body::from("message=%2Fhelp"))
                .unwrap(),
        )
        .await
        .unwrap();
    let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    let html = String::from_utf8(body.to_vec()).unwrap();

    assert!(html.contains("<details id=\"command-output\""));
    assert!(html.contains("hx-swap-oob=\"outerHTML\""));
    assert!(html.contains("<code>/help</code>"));
    assert!(html.contains("/remember"));
}

#[test]
fn list_items_mark_the_active_configuration_in_selectors() {
    let items = vec![
        AiConfiguration {
            id: "test-id-1".to_owned(),
            name: "Test configuration 1".to_owned(),
            interaction_method: genai::adapter::AdapterKind::OpenAIResp,
            model_id: String::new(),
            url: String::new(),
            persona_text: String::new(),
            context_window_tokens: crate::ai_config::DEFAULT_CONTEXT_WINDOW_TOKENS,
            max_output_tokens: crate::ai_config::DEFAULT_MAX_OUTPUT_TOKENS,
            reasoning_mode: crate::ai_config::ReasoningMode::Default,
            pricing: crate::ai_config::ModelPricing::default(),
        },
        AiConfiguration {
            id: "test-id-2".to_owned(),
            name: "Test configuration 2".to_owned(),
            interaction_method: genai::adapter::AdapterKind::OpenAIResp,
            model_id: String::new(),
            url: String::new(),
            persona_text: String::new(),
            context_window_tokens: crate::ai_config::DEFAULT_CONTEXT_WINDOW_TOKENS,
            max_output_tokens: crate::ai_config::DEFAULT_MAX_OUTPUT_TOKENS,
            reasoning_mode: crate::ai_config::ReasoningMode::Default,
            pricing: crate::ai_config::ModelPricing::default(),
        },
    ]
    .into_iter()
    .map(|c| ConfigurationListItem::from_configuration(&c, false))
    .collect::<Vec<_>>();

    let selector = templates::render_active_configuration(&items, Some("test-id-1"), false)
        .expect("selector should render");
    let menu = templates::render_navigation_models(&items, Some("test-id-1"), "")
        .expect("menu should render");

    assert!(selector.contains("Model: Test configuration 1"));
    assert!(menu.contains("aria-label=\"Selected\">✓</span> Test configuration 1"));
    assert!(menu.contains("(API key needed)"));
    assert!(!menu.contains("aria-label=\"Selected\">✓</span> Test configuration 2"));
}

#[tokio::test]
async fn should_scope_model_discovery_errors_to_the_requested_new_draft() {
    let app = crate::app::tests::new_for_test();
    for number in [1, 2] {
        let response = router(app.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/fragments/ai-configurations/new/models")
                    .header(header::HOST, HTTP_HOST)
                    .header(header::ORIGIN, HTTP_ORIGIN)
                    .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
                    .body(Body::from(format!("draft_number={number}")))
                    .unwrap(),
            )
            .await
            .unwrap();
        let html = String::from_utf8(
            to_bytes(response.into_body(), usize::MAX)
                .await
                .unwrap()
                .to_vec(),
        )
        .unwrap();
        assert!(html.contains(&format!("id=\"model-discovery-new-{number}\"")));
        assert!(html.contains("Choose a provider"));
    }
}

#[tokio::test]
async fn should_apply_a_whole_persona_list_and_return_updated_selectors() {
    let app = crate::app::tests::new_for_test();
    app.ai
        .configurations
        .create_persona("First", "Original")
        .unwrap();
    app.ai
        .configurations
        .create_persona("Second", "Original")
        .unwrap();
    let snapshot = app
        .ai
        .configurations
        .management_snapshot(crate::ai_config::ManagementKind::Personas)
        .unwrap();
    let mut draft = serde_json::to_value(snapshot.rows).unwrap();
    draft["baseline"] = snapshot.baseline.into();
    draft["rows"][1]["persona_text"] = "Edited second".into();
    let body = url::form_urlencoded::Serializer::new(String::new())
        .append_pair("draft", &draft.to_string())
        .append_pair("action", "apply")
        .finish();
    let response = router(app.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/management/personas")
                .header(header::HOST, HTTP_HOST)
                .header(header::ORIGIN, HTTP_ORIGIN)
                .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
                .body(Body::from(body))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let html = String::from_utf8(
        to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap()
            .to_vec(),
    )
    .unwrap();
    assert!(html.contains("data-saved=\"true\" data-close=\"false\""));
    assert!(!html.contains("Saved"));
    assert!(html.contains("Edited second"));
    assert!(html.contains("hx-target=\"#persona-selector\""));
    assert!(html.contains("hx-target=\"#active-configuration\""));
    assert_eq!(
        app.ai.configurations.list_personas().unwrap().0[2].persona_text,
        "Edited second"
    );
}

#[tokio::test]
async fn should_return_only_an_error_fragment_when_management_validation_fails() {
    let app = crate::app::tests::new_for_test();
    app.ai
        .configurations
        .create_persona("First", "Original")
        .unwrap();
    let snapshot = app
        .ai
        .configurations
        .management_snapshot(crate::ai_config::ManagementKind::Personas)
        .unwrap();
    let mut draft = serde_json::to_value(snapshot.rows).unwrap();
    draft["baseline"] = snapshot.baseline.into();
    draft["rows"][0]["persona_text"] = "".into();
    let body = url::form_urlencoded::Serializer::new(String::new())
        .append_pair("draft", &draft.to_string())
        .append_pair("action", "ok")
        .finish();
    let response = router(app)
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/management/personas")
                .header(header::HOST, HTTP_HOST)
                .header(header::ORIGIN, HTTP_ORIGIN)
                .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
                .body(Body::from(body))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::CONFLICT);
    let html = String::from_utf8(
        to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap()
            .to_vec(),
    )
    .unwrap();
    assert!(html.contains("hx-target=\"#management-error\""));
    assert!(!html.contains("id=\"management-list\""));
    assert!(html.contains("Persona instructions must contain"));
}

#[tokio::test]
async fn should_list_orphaned_keys_without_exposing_their_values() {
    let app = crate::app::tests::new_for_test();
    let id = app
        .ai
        .configurations
        .create_provider(
            "Provider",
            genai::adapter::AdapterKind::OpenAI,
            "https://example.com/",
        )
        .unwrap();
    app.ai
        .configurations
        .save_provider_api_key(&id, "sentinel-must-not-render")
        .unwrap();
    app.ai.configurations.delete_provider(&id).unwrap();
    let response = router(app)
        .oneshot(
            Request::builder()
                .uri("/ai-keys")
                .header(header::HOST, HTTP_HOST)
                .header("HX-Request", "true")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let html = String::from_utf8(
        to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap()
            .to_vec(),
    )
    .unwrap();
    assert!(html.contains("Unassigned API keys (1)"));
    assert!(html.contains("id=\"unassigned-api-keys\""));
    assert!(html.contains(&format!("ai-configuration-{id}")));
    assert!(html.contains(&format!("id=\"unassigned-key-{id}\"")));
    assert!(html.contains(&format!("name=\"id\" value=\"{id}\"")));
    assert!(html.contains("data-unassigned-toggle-all"));
    assert!(html.contains("Toggle all"));
    let toggle = html.find("data-unassigned-toggle-all").unwrap();
    let delete = html
        .find("data-unassigned-delete disabled>Delete selected</button>")
        .unwrap();
    let list = html.find("class=\"unassigned-keys-list\"").unwrap();
    assert!(toggle < delete && delete < list);
    assert!(html.contains("data-unassigned-delete disabled>Delete selected</button>"));
    assert!(!html.contains("Delete API key"));
    assert!(!html.contains(&format!("id=\"credential-{id}\"")));
    assert!(!html.contains("sentinel-must-not-render"));
    assert!(!html.contains("name=\"api_key\""));
}

#[tokio::test]
async fn should_list_providers_alphabetically_with_vault_credential_ids() {
    let app = crate::app::tests::new_for_test();
    let zeta = app
        .ai
        .configurations
        .create_provider(
            "Zeta",
            genai::adapter::AdapterKind::OpenAI,
            "https://zeta.example/",
        )
        .unwrap();
    let beta = app
        .ai
        .configurations
        .create_provider(
            "beta",
            genai::adapter::AdapterKind::OpenAI,
            "https://beta.example/",
        )
        .unwrap();
    let alpha = app
        .ai
        .configurations
        .create_provider(
            "Alpha",
            genai::adapter::AdapterKind::OpenAI,
            "https://alpha.example/",
        )
        .unwrap();
    let response = router(app)
        .oneshot(
            Request::builder()
                .uri("/ai-keys")
                .header(header::HOST, HTTP_HOST)
                .header("HX-Request", "true")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let html = String::from_utf8(
        to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap()
            .to_vec(),
    )
    .unwrap();
    let alpha_pos = html.find(&format!("id=\"credential-{alpha}\"")).unwrap();
    let beta_pos = html.find(&format!("id=\"credential-{beta}\"")).unwrap();
    let zeta_pos = html.find(&format!("id=\"credential-{zeta}\"")).unwrap();
    assert!(alpha_pos < beta_pos && beta_pos < zeta_pos);
    for id in [&alpha, &beta, &zeta] {
        assert!(
            html.contains(&format!("Credential ID: <code>ai-configuration-{id}")),
            "{id}"
        );
    }
    assert!(html.contains("Unassigned API keys (0)"));
    assert!(html.contains("class=\"unassigned-keys-empty\">None</p>"));
}

#[tokio::test]
async fn should_delete_only_the_selected_unassigned_api_keys() {
    let app = crate::app::tests::new_for_test();
    let kept = app
        .ai
        .configurations
        .create_provider(
            "Kept",
            genai::adapter::AdapterKind::OpenAI,
            "https://kept.example/",
        )
        .unwrap();
    app.ai
        .configurations
        .save_provider_api_key(&kept, "kept-key")
        .unwrap();
    let selected = app
        .ai
        .configurations
        .create_provider(
            "Selected orphan",
            genai::adapter::AdapterKind::OpenAI,
            "https://selected.example/",
        )
        .unwrap();
    app.ai
        .configurations
        .save_provider_api_key(&selected, "selected-key")
        .unwrap();
    app.ai.configurations.delete_provider(&selected).unwrap();
    let remaining = app
        .ai
        .configurations
        .create_provider(
            "Remaining orphan",
            genai::adapter::AdapterKind::OpenAI,
            "https://remaining.example/",
        )
        .unwrap();
    app.ai
        .configurations
        .save_provider_api_key(&remaining, "remaining-key")
        .unwrap();
    app.ai.configurations.delete_provider(&remaining).unwrap();

    let response = router(app.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/ai-keys/unassigned/delete")
                .header(header::HOST, HTTP_HOST)
                .header(header::ORIGIN, HTTP_ORIGIN)
                .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
                .header("HX-Request", "true")
                .body(Body::from(format!("id={kept}&id={selected}")))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let html = String::from_utf8(
        to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap()
            .to_vec(),
    )
    .unwrap();
    assert!(html.contains("Deleted 1 unassigned API key."));
    assert!(html.contains(&format!("id=\"credential-{kept}\"")));
    assert!(html.contains("Unassigned API keys (1)"));
    assert!(!html.contains(&format!("unassigned-key-{selected}")));
    assert!(html.contains(&format!("unassigned-key-{remaining}")));
    assert!(!html.contains("selected-key"));
    assert!(!html.contains("remaining-key"));

    let credentials = app.ai.configurations.list_credentials().unwrap();
    let kept_entry = credentials.iter().find(|c| c.id == kept).unwrap();
    assert_eq!(kept_entry.provider_name.as_deref(), Some("Kept"));
    assert!(kept_entry.saved);
    assert!(credentials.iter().all(|c| c.id != selected));
    assert!(credentials
        .iter()
        .any(|c| c.id == remaining && c.provider_name.is_none()));
}

#[tokio::test]
async fn should_reject_unassigned_key_deletion_from_another_origin() {
    let app = crate::app::tests::new_for_test();
    let response = router(app)
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/ai-keys/unassigned/delete")
                .header(header::HOST, HTTP_HOST)
                .header(header::ORIGIN, "https://example.com")
                .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
                .body(Body::from("id=example"))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn should_update_only_the_selected_credential_row_after_saving_a_key() {
    let app = crate::app::tests::new_for_test();
    let id = app
        .ai
        .configurations
        .create_provider(
            "Provider",
            genai::adapter::AdapterKind::OpenAI,
            "https://example.com/",
        )
        .unwrap();
    let response = router(app)
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!("/ai-keys/{id}"))
                .header(header::HOST, HTTP_HOST)
                .header(header::ORIGIN, HTTP_ORIGIN)
                .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
                .body(Body::from("api_key=sentinel-must-not-render"))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let html = String::from_utf8(
        to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap()
            .to_vec(),
    )
    .unwrap();
    assert!(html.contains(&format!("id=\"credential-{id}\"")));
    assert!(html.contains("API key saved."));
    assert!(!html.contains("id=\"api-keys\""));
    assert!(!html.contains("sentinel-must-not-render"));
}

#[tokio::test]
async fn should_preserve_key_rows_when_a_key_request_has_an_invalid_origin() {
    let app = crate::app::tests::new_for_test();
    for path in ["/ai-keys/example", "/ai-keys/example/delete"] {
        let response = router(app.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(path)
                    .header(header::HOST, HTTP_HOST)
                    .header(header::ORIGIN, "https://example.com")
                    .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
                    .body(Body::from("api_key=sentinel-must-not-render"))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::FORBIDDEN);
        let html = String::from_utf8(
            to_bytes(response.into_body(), usize::MAX)
                .await
                .unwrap()
                .to_vec(),
        )
        .unwrap();
        assert!(html.contains("hx-target=\"#api-keys-status\""));
        assert!(html.contains("Request origin not allowed."));
        assert!(!html.contains("sentinel-must-not-render"));
    }
}

#[tokio::test]
async fn conversation_markdown_endpoint_uses_all_messages() {
    let app = crate::app::tests::new_for_test();
    for message in [
        DisplayMessage::new(DisplayMessageKind::User, "Question"),
        DisplayMessage::new(DisplayMessageKind::Diagnostic, "/tools"),
        DisplayMessage::new(DisplayMessageKind::Tracing, "DEBUG: 2 requests"),
        DisplayMessage::new(DisplayMessageKind::Status, "Connected"),
        DisplayMessage::new(DisplayMessageKind::Warning, "Heads up"),
        DisplayMessage::new(DisplayMessageKind::Companion, "**Answer**"),
    ] {
        app.notifier().notify(message);
    }
    for _ in 0..50 {
        if app.history.subscribe(None).0.len() == 6 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }

    let response = router(app)
        .oneshot(
            Request::builder()
                .uri("/conversation.md?diagnostic=true&tracing=true")
                .header(header::HOST, HTTP_HOST)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        response.headers()[header::CONTENT_TYPE],
        "text/markdown; charset=utf-8"
    );
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    assert_eq!(
        String::from_utf8(body.to_vec()).unwrap(),
        "**You:**\n\nQuestion\n\n**Diagnostic:**\n\n/tools\n\n**Tracing:**\n\nDEBUG: 2 requests\n\n**Status:**\n\nConnected\n\n**Warning:**\n\nHeads up\n\n**Companion:**\n\n**Answer**"
    );
}

#[tokio::test]
async fn copying_the_conversation_reports_success_without_including_the_notice() {
    let app = crate::app::tests::new_for_test();
    app.notifier()
        .notify(DisplayMessage::new(DisplayMessageKind::User, "Question"));
    for _ in 0..50 {
        if app.history.subscribe(None).0.len() == 1 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }

    let response = router(app.clone())
        .oneshot(
            Request::builder()
                .uri("/conversation.md")
                .header(header::HOST, HTTP_HOST)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    let transcript = String::from_utf8(body.to_vec()).unwrap();
    assert_eq!(transcript, "**You:**\n\nQuestion");
    assert!(!transcript.contains("Conversation copied as Markdown."));

    // The confirmation is a side effect of the request, so it appears in the
    // notification stream the browser is already consuming.
    let events = get_events_body(&app, None).await;
    assert!(events.contains("Conversation copied as Markdown."));
}

#[tokio::test]
async fn copying_an_empty_conversation_reports_that_there_is_nothing_to_copy() {
    let app = crate::app::tests::new_for_test();

    let response = router(app.clone())
        .oneshot(
            Request::builder()
                .uri("/conversation.md")
                .header(header::HOST, HTTP_HOST)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    assert_eq!(String::from_utf8(body.to_vec()).unwrap(), "");

    let events = get_events_body(&app, None).await;
    assert!(events.contains("There is no conversation to copy."));
}

#[tokio::test]
async fn should_filter_and_group_copied_notifications_when_kinds_are_hidden() {
    let app = crate::app::tests::new_for_test();
    for (kind, text) in [
        (DisplayMessageKind::User, "first"),
        (DisplayMessageKind::Status, "always visible"),
        (DisplayMessageKind::User, "second"),
        (DisplayMessageKind::Warning, "warning"),
        (DisplayMessageKind::User, "third"),
    ] {
        app.notifier().notify(DisplayMessage::new(kind, text));
    }

    let response = router(app)
        .oneshot(
            Request::builder()
                .uri("/conversation.md?diagnostic=false")
                .header(header::HOST, HTTP_HOST)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    assert_eq!(
        String::from_utf8(body.to_vec()).unwrap(),
        "**You:**\n\nfirst\n\n**Status:**\n\nalways visible\n\n**You:**\n\nsecond\n\n**Warning:**\n\nwarning\n\n**You:**\n\nthird"
    );
}

#[tokio::test]
async fn should_include_status_messages_in_copied_notifications_without_a_filter() {
    let app = crate::app::tests::new_for_test();
    for (kind, text) in [
        (DisplayMessageKind::User, "first"),
        (DisplayMessageKind::Status, "status"),
        (DisplayMessageKind::User, "second"),
    ] {
        app.notifier().notify(DisplayMessage::new(kind, text));
    }

    let response = router(app)
        .oneshot(
            Request::builder()
                .uri("/conversation.md")
                .header(header::HOST, HTTP_HOST)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    assert_eq!(
        String::from_utf8(body.to_vec()).unwrap(),
        "**You:**\n\nfirst\n\n**Status:**\n\nstatus\n\n**You:**\n\nsecond"
    );
}

#[tokio::test]
async fn should_exclude_tracing_and_join_visible_groups_when_tracing_is_hidden() {
    let app = crate::app::tests::new_for_test();
    for (kind, text) in [
        (DisplayMessageKind::User, "first"),
        (DisplayMessageKind::Tracing, "DEBUG: trace"),
        (DisplayMessageKind::User, "second"),
    ] {
        app.notifier().notify(DisplayMessage::new(kind, text));
    }

    let response = router(app)
        .oneshot(
            Request::builder()
                .uri("/conversation.md")
                .header(header::HOST, HTTP_HOST)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    assert_eq!(
        String::from_utf8(body.to_vec()).unwrap(),
        "**You:**\n\nfirst\n\nsecond"
    );
}

#[tokio::test]
async fn should_include_italicized_automatic_text_in_copied_conversation_when_enabled() {
    let app = crate::app::tests::new_for_test();
    app.notifier().notify(
        DisplayMessage::new(
            DisplayMessageKind::User,
            "Player messages:\n\nquestion\n\nContext",
        )
        .with_automatic_prefix_len("Player messages:\n\n".len())
        .with_automatic_suffix_len("\n\nContext".len()),
    );

    let response = router(app)
        .oneshot(
            Request::builder()
                .uri("/conversation.md?automatic=true")
                .header(header::HOST, HTTP_HOST)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    assert_eq!(
        String::from_utf8(body.to_vec()).unwrap(),
        "**You:**\n\n*Player messages:*\n\nquestion\n\n*Context*"
    );
}

#[tokio::test]
async fn should_include_italicized_automatic_prompt_cards_only_when_enabled() {
    let app = crate::app::tests::new_for_test();
    app.notifier().notify(DisplayMessage::automatic_prompt(
        "No player message.\n\nCheck in.",
    ));
    app.notifier()
        .notify(DisplayMessage::new(DisplayMessageKind::Companion, "Answer"));

    let mut expected = Vec::new();
    for uri in ["/conversation.md", "/conversation.md?automatic=true"] {
        let response = router(app.clone())
            .oneshot(
                Request::builder()
                    .uri(uri)
                    .header(header::HOST, HTTP_HOST)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        expected.push(String::from_utf8(body.to_vec()).unwrap());
    }
    assert_eq!(
        expected,
        vec![
            "**Companion:**\n\nAnswer".to_owned(),
            // The confirmation from the first copy is itself a status message,
            // so it is part of the transcript served to the second copy.
            "**Automatic prompt:**\n\n*No player message.*\n\n*Check in.*\n\n**Companion:**\n\nAnswer\n\n**Status:**\n\nConversation copied as Markdown."
                .to_owned(),
        ]
    );
}

#[tokio::test]
async fn should_include_tracing_in_copied_notifications_when_tracing_is_enabled() {
    let app = crate::app::tests::new_for_test();
    app.notifier().notify(DisplayMessage::new(
        DisplayMessageKind::Tracing,
        "DEBUG: trace",
    ));

    let response = router(app)
        .oneshot(
            Request::builder()
                .uri("/conversation.md?tracing=true")
                .header(header::HOST, HTTP_HOST)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    assert_eq!(
        String::from_utf8(body.to_vec()).unwrap(),
        "**Tracing:**\n\nDEBUG: trace"
    );
}

#[tokio::test]
async fn resume_chat_requires_local_origin_and_clears_blocked_state() {
    let app = crate::app::tests::new_for_test();
    let svc = router(app.clone());
    let status_response = svc
        .clone()
        .oneshot(
            Request::builder()
                .uri("/ui-events")
                .header(header::HOST, HTTP_HOST)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(status_response.status(), StatusCode::OK);
    assert!(status_response.headers()[header::CONTENT_TYPE]
        .to_str()
        .unwrap()
        .starts_with("text/event-stream"));
    let mut status_events = status_response.into_body().into_data_stream();
    let initial_status = next_event_containing(&mut status_events, "id=\"chat-state\"").await;
    assert!(!initial_status.contains(">Blocked</span>"));

    let mut state_changes = app.subscribe_chat_state();
    let worker = tokio::spawn(app.clone().run_companion_worker());
    app.submit_user_input("A request without an active configuration".to_owned())
        .unwrap();

    tokio::time::timeout(std::time::Duration::from_secs(2), async {
        loop {
            if *state_changes.borrow_and_update() == ChatState::Blocked {
                break;
            }
            state_changes.changed().await.unwrap();
        }
    })
    .await
    .expect("chat should become blocked without an active configuration");

    let blocked_status = next_event_containing(&mut status_events, ">Blocked</span>").await;
    assert!(blocked_status.contains("id=\"chat-state\""));
    assert!(blocked_status.contains("Resume AI processing"));

    let rejected = svc
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/chat/resume")
                .header(header::HOST, HTTP_HOST)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(rejected.status(), StatusCode::FORBIDDEN);
    assert_eq!(app.chat_state(), ChatState::Blocked);

    let resumed = svc
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/chat/resume")
                .header(header::HOST, HTTP_HOST)
                .header(header::ORIGIN, HTTP_ORIGIN)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resumed.status(), StatusCode::NO_CONTENT);
    assert_eq!(app.chat_state(), ChatState::Idle);
    let idle_status = next_event_containing(&mut status_events, "id=\"chat-state\"").await;
    assert!(!idle_status.contains(">Blocked</span>"));
    worker.abort();
}

#[test]
fn replay_and_live_messages_render_identically_and_only_live_beeps() {
    let message = DisplayMessage::new(DisplayMessageKind::Companion, "**Hello**").with_beep(true);
    let replay = notification_events(0, 7, &message, false, false);
    let live = notification_events(0, 7, &message, true, false);

    assert_eq!(replay.len(), 1);
    assert_eq!(live.len(), 2);
    assert_eq!(format!("{:?}", replay[0]), format!("{:?}", live[0]));
}

#[test]
fn only_eligible_user_inputs_offer_a_rollback_button() {
    let input = DisplayMessage::new(DisplayMessageKind::User, "hello")
        .with_input_state(InputState::Pending);
    assert!(rollback_eligible(&input, 5, Some(NotificationId(5))));
    assert!(rollback_eligible(&input, 6, Some(NotificationId(5))));
    assert!(!rollback_eligible(&input, 4, Some(NotificationId(5))));
    assert!(!rollback_eligible(&input, 5, None));
    let companion = DisplayMessage::new(DisplayMessageKind::Companion, "hi");
    assert!(!rollback_eligible(&companion, 5, Some(NotificationId(5))));
}

#[test]
fn rendered_notifications_group_automatic_text_with_explicit_text() {
    let message = DisplayMessage::new(DisplayMessageKind::User, "automaticprefixexplicit")
        .with_automatic_prefix_len("automaticprefix".len());
    let rendered = templates::render_notification(1, &message, false).unwrap();
    assert!(
        rendered.contains("<div class=\"notification-automatic notification-automatic-prefix\">")
    );
    assert!(rendered.contains("<pre class=\"notification-automatic-text\">automaticprefix</pre>"));
    assert!(rendered.contains("explicit"));
    assert!(!rendered.contains("automaticprefixexplicit"));
}

#[tokio::test]
async fn automatic_text_updates_stream_as_out_of_band_notification_replacements() {
    let app = crate::app::tests::new_for_test();
    let response = router(app.clone())
        .oneshot(
            Request::builder()
                .uri("/ui-events")
                .header(header::HOST, HTTP_HOST)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let mut stream = response.into_body().into_data_stream();
    let id = app
        .notifier()
        .notify(DisplayMessage::new(DisplayMessageKind::User, "question"));
    assert!(app
        .history
        .set_automatic_text(id, "Player messages:\n\n", ""));
    let event = next_event_containing(&mut stream, "hx-swap-oob=\"true\"").await;
    assert!(event.contains("id=\"notif-1\""));
    assert!(event.contains("Automatic prompt text"));
    assert!(event.contains("Player messages:"));
    assert!(event.contains("question"));
}

#[test]
fn an_eligible_notification_renders_a_rollback_button_and_an_ineligible_one_does_not() {
    let message =
        DisplayMessage::new(DisplayMessageKind::User, "hello").with_input_state(InputState::Done);
    let eligible = templates::render_notification(1, &message, true).unwrap();
    assert!(eligible.contains("rollback-form"));
    assert!(eligible.contains("/rollback/1"));
    // `novalidate` stops htmx from validating the (possibly empty) required
    // editor it includes, which would abort the request.
    assert!(eligible.contains("novalidate"));
    let ineligible = templates::render_notification(1, &message, false).unwrap();
    assert!(!ineligible.contains("rollback-form"));
}

#[tokio::test]
async fn lifecycle_state_streams_initial_and_changed_fortress_status() {
    let app = crate::app::tests::new_for_test();
    let response = router(app.clone())
        .oneshot(
            Request::builder()
                .uri("/ui-events")
                .header(header::HOST, HTTP_HOST)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let mut stream = response.into_body().into_data_stream();
    let initial = next_event_containing(&mut stream, "DFHack unavailable").await;
    assert!(initial.contains("id=\"lifecycle-state\""));

    app.update_lifecycle(
        true,
        true,
        Some("Bridgedmine".to_owned()),
        Some("a".to_owned()),
    );
    let updated = next_event_containing(&mut stream, "Bridgedmine").await;
    assert!(
        updated.contains("data-lifecycle-state=\"map-loaded\"") && updated.contains("Bridgedmine")
    );
}

#[tokio::test]
async fn rollback_floor_events_streams_the_floor_as_a_named_event() {
    let app = crate::app::tests::new_for_test();
    let response = router(app)
        .oneshot(
            Request::builder()
                .uri("/ui-events")
                .header(header::HOST, HTTP_HOST)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let mut stream = response.into_body().into_data_stream();
    let event = next_event_containing(&mut stream, "event: rollback-floor").await;
    assert!(event.contains("data: "));
}

async fn get_events_body(app: &Arc<CompanionApp>, last_event_id: Option<&str>) -> String {
    let mut request = Request::builder()
        .uri("/ui-events")
        .header(header::HOST, HTTP_HOST);
    if let Some(last_event_id) = last_event_id {
        request = request.header("last-event-id", last_event_id);
    }
    let response = router(app.clone())
        .oneshot(request.body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let mut stream = response.into_body().into_data_stream();
    let mut body = String::new();
    // Collect whatever has arrived so far; the stream never ends on its
    // own, so a short timeout stands in for "nothing more is coming".
    while let Ok(Some(Ok(chunk))) =
        tokio::time::timeout(std::time::Duration::from_millis(200), stream.next()).await
    {
        body.push_str(&String::from_utf8_lossy(&chunk));
    }
    body
}

#[tokio::test]
async fn should_stream_initial_and_updated_ui_state_with_notifications_on_one_connection() {
    let app = crate::app::tests::new_for_test();
    app.notifier()
        .notify(DisplayMessage::new(DisplayMessageKind::Status, "history"));
    let response = router(app.clone())
        .oneshot(
            Request::builder()
                .uri("/ui-events")
                .header(header::HOST, HTTP_HOST)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let mut stream = response.into_body().into_data_stream();
    let mut body = String::new();
    tokio::time::timeout(std::time::Duration::from_secs(2), async {
        while ![
            "id: 0:1",
            "id=\"chat-state\" hx-swap-oob=\"innerHTML\"",
            "id=\"chat-actions\" hx-swap-oob=\"innerHTML\"",
            "id=\"lifecycle-state\" hx-swap-oob=\"innerHTML\"",
            "id=\"persona-selector\" hx-swap-oob=\"innerHTML\"",
            "id=\"checkin-control\" hx-swap-oob=\"innerHTML\"",
            "event: rollback-floor",
        ]
        .iter()
        .all(|text| body.contains(text))
        {
            body.push_str(&String::from_utf8_lossy(
                &stream.next().await.unwrap().unwrap(),
            ));
        }
    })
    .await
    .expect("all initial state and history should arrive");
    for event in body
        .split("\n\n")
        .filter(|event| event.contains("hx-swap-oob"))
    {
        assert!(!event.lines().any(|line| line.starts_with("id: ")));
    }

    app.set_paused(true);
    app.update_lifecycle(true, true, Some("Test fortress".into()), Some("a".into()));
    app.refresh_checkin_settings();
    app.notifier()
        .notify(DisplayMessage::new(DisplayMessageKind::Companion, "live message").with_beep(true));
    tokio::time::timeout(std::time::Duration::from_secs(2), async {
        while !(body.contains("Resume companion")
            && body.contains("Test fortress")
            && body.matches("id=\"checkin-control\" hx-swap-oob=").count() == 2
            && body.contains("live message")
            && body.contains("event: beep"))
        {
            body.push_str(&String::from_utf8_lossy(
                &stream.next().await.unwrap().unwrap(),
            ));
        }
    })
    .await
    .expect("state changes and live notifications should arrive");
}

#[tokio::test]
async fn should_resume_notifications_and_refresh_ui_state_on_one_connection() {
    let app = crate::app::tests::new_for_test();
    for message in ["already seen", "missed message"] {
        app.notifier()
            .notify(DisplayMessage::new(DisplayMessageKind::Status, message));
    }
    let response = router(app)
        .oneshot(
            Request::builder()
                .uri("/ui-events")
                .header(header::HOST, HTTP_HOST)
                .header("last-event-id", "0:1")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let mut stream = response.into_body().into_data_stream();
    let mut body = String::new();
    tokio::time::timeout(std::time::Duration::from_secs(2), async {
        while !body.contains("id: 0:2")
            || !body.contains("id=\"checkin-control\" hx-swap-oob=")
            || !body.contains("event: rollback-floor")
        {
            body.push_str(&String::from_utf8_lossy(
                &stream.next().await.unwrap().unwrap(),
            ));
        }
    })
    .await
    .expect("replay and current UI state should arrive");
    assert!(!body.contains("already seen"));
    assert!(body.contains("missed message"));
}

#[tokio::test]
async fn should_reset_and_replay_notifications_on_unified_stream_after_rollback() {
    let app = crate::app::tests::new_for_test();
    let id = app
        .notifier()
        .notify(DisplayMessage::new(DisplayMessageKind::Status, "removed"));
    app.history.truncate_from(id);
    app.notifier()
        .notify(DisplayMessage::new(DisplayMessageKind::Companion, "retained").with_beep(true));
    let response = router(app)
        .oneshot(
            Request::builder()
                .uri("/ui-events")
                .header(header::HOST, HTTP_HOST)
                .header("last-event-id", "0:1")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let mut stream = response.into_body().into_data_stream();
    let mut body = String::new();
    tokio::time::timeout(std::time::Duration::from_secs(2), async {
        while !body.contains("id: 1:2") || !body.contains("event: rollback-floor") {
            body.push_str(&String::from_utf8_lossy(
                &stream.next().await.unwrap().unwrap(),
            ));
        }
    })
    .await
    .expect("reset and replay should arrive");
    assert!(body.find("event: reset").unwrap() < body.find("retained").unwrap());
    assert!(!body.contains("removed"));
    assert!(!body.contains("event: beep"));
}

#[tokio::test]
async fn a_fresh_connection_gets_the_full_backlog_with_epoch_qualified_ids() {
    let app = crate::app::tests::new_for_test();
    app.notifier()
        .notify(DisplayMessage::new(DisplayMessageKind::Status, "first"));
    for _ in 0..50 {
        if app.history.subscribe(None).0.len() == 1 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }

    let body = get_events_body(&app, None).await;

    assert!(body.contains("id: 0:1"));
    assert!(body.contains("notif-1"));
    assert!(!body.contains("event: reset"));
}

#[tokio::test]
async fn reconnecting_within_the_same_epoch_resumes_after_the_given_id() {
    let app = crate::app::tests::new_for_test();
    app.notifier()
        .notify(DisplayMessage::new(DisplayMessageKind::Status, "first"));
    app.notifier()
        .notify(DisplayMessage::new(DisplayMessageKind::Status, "second"));
    for _ in 0..50 {
        if app.history.subscribe(None).0.len() == 2 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }

    let body = get_events_body(&app, Some("0:1")).await;

    assert!(!body.contains("event: reset"));
    assert!(!body.contains("notif-1\""));
    assert!(body.contains("id: 0:2"));
    assert!(body.contains("notif-2"));
}

#[tokio::test]
async fn reconnecting_with_a_stale_epoch_gets_a_reset_then_the_full_backlog() {
    let app = crate::app::tests::new_for_test();
    let id = app
        .notifier()
        .notify(DisplayMessage::new(DisplayMessageKind::Status, "first"));
    for _ in 0..50 {
        if app.history.subscribe(None).0.len() == 1 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    app.history.truncate_from(id);
    app.notifier().notify(DisplayMessage::new(
        DisplayMessageKind::Status,
        "after truncation",
    ));
    for _ in 0..50 {
        if app.history.subscribe(None).0.len() == 1 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }

    // This client remembers epoch 0's last id, which no longer exists.
    let body = get_events_body(&app, Some("0:1")).await;

    let reset_at = body
        .find("event: reset")
        .expect("a reset event should be sent");
    let backlog_at = body
        .find("after truncation")
        .expect("the full backlog should replay after the reset");
    assert!(reset_at < backlog_at);
    assert!(body.contains("id: 1:"));
}

#[tokio::test]
async fn should_replay_retained_notifications_once_when_the_live_stream_lags() {
    let app = crate::app::tests::new_for_test();
    let response = router(app.clone())
        .oneshot(
            Request::builder()
                .uri("/ui-events")
                .header(header::HOST, HTTP_HOST)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let mut stream = response.into_body().into_data_stream();

    for i in 1..=150 {
        app.notifier().notify(DisplayMessage::new(
            DisplayMessageKind::Status,
            format!("message {i}"),
        ));
    }

    let mut body = String::new();
    tokio::time::timeout(std::time::Duration::from_secs(2), async {
        while !body.contains("id: 0:150\n")
            || !body.contains("id=\"checkin-control\" hx-swap-oob=")
            || !body.contains("id=\"chat-state\" hx-swap-oob=")
            || !body.contains("id=\"lifecycle-state\" hx-swap-oob=")
            || !body.contains("event: rollback-floor")
        {
            let chunk = stream.next().await.unwrap().unwrap();
            body.push_str(&String::from_utf8_lossy(&chunk));
        }
    })
    .await
    .unwrap();
    assert!(body.find("event: reset").unwrap() < body.find("id: 0:1\n").unwrap());
    assert_eq!(body.matches("id: 0:").count(), 150);
    assert!(
        tokio::time::timeout(std::time::Duration::from_millis(100), stream.next())
            .await
            .is_err()
    );
}

#[tokio::test]
async fn a_live_input_state_change_is_sent_as_an_out_of_band_swap() {
    let app = crate::app::tests::new_for_test();
    // An active (if unreachable) configuration, so the turn actually
    // starts and transitions the input to Processing instead of the
    // session blocking for lack of one.
    let config = app
        .ai
        .configurations
        .create(
            "test config",
            genai::adapter::AdapterKind::OpenAI,
            "test-model",
            "https://api.openai.com/v1/",
            "Test Persona instructions.",
        )
        .unwrap();
    app.ai.configurations.set_active(Some(&config.id)).unwrap();
    let worker = tokio::spawn(app.clone().run_companion_worker());
    let request = Request::builder()
        .uri("/ui-events")
        .header(header::HOST, HTTP_HOST)
        .body(Body::empty())
        .unwrap();
    let response = router(app.clone()).oneshot(request).await.unwrap();
    let mut stream = response.into_body().into_data_stream();

    app.submit_user_input("hello".to_owned()).unwrap();

    let mut body = String::new();
    let found_state_change = tokio::time::timeout(std::time::Duration::from_secs(2), async {
        loop {
            let chunk = stream.next().await.unwrap().unwrap();
            body.push_str(&String::from_utf8_lossy(&chunk));
            if body.contains("notif-state-1\" class=\"input-state\" data-input-state=\"processing\" hx-swap-oob=\"true\"") {
                break;
            }
        }
    })
    .await;

    assert!(
        found_state_change.is_ok(),
        "expected an input-state swap; got: {body}"
    );
    assert!(body.contains("notif-state-1"));
    assert!(body.contains("data-input-state=\"processing\""));
    worker.abort();
}

#[tokio::test]
async fn should_end_the_event_stream_when_shutdown_is_requested() {
    let app = crate::app::tests::new_for_test();
    let response = router(app.clone())
        .oneshot(
            Request::builder()
                .uri("/ui-events")
                .header(header::HOST, HTTP_HOST)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();

    app.initiate_shutdown();

    tokio::time::timeout(
        std::time::Duration::from_secs(5),
        to_bytes(response.into_body(), usize::MAX),
    )
    .await
    .expect("the stream should end")
    .unwrap();
}

async fn post_settings_window(app: &Arc<CompanionApp>, body: String) -> (StatusCode, String) {
    let response = router(app.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/settings-window")
                .header(header::HOST, HTTP_HOST)
                .header(header::ORIGIN, HTTP_ORIGIN)
                .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
                .body(Body::from(body))
                .unwrap(),
        )
        .await
        .unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    (status, String::from_utf8(bytes.to_vec()).unwrap())
}

/// Two model profiles, the first of them active.
fn two_model_test_app() -> (Arc<CompanionApp>, String, String) {
    let app = crate::app::tests::new_for_test();
    let repository = &app.ai.configurations;
    let provider = repository
        .create_provider(
            "Example",
            genai::adapter::AdapterKind::OpenAI,
            "https://example.com/",
        )
        .unwrap();
    let [first, second] = ["First", "Second"].map(|name| {
        crate::ai_config::tests::create_model_for_provider(repository, &provider, name, "model")
            .unwrap()
            .id
    });
    repository.set_active(Some(&first)).unwrap();
    (app, first, second)
}

#[tokio::test]
async fn should_save_a_setting_edited_from_its_current_value() {
    let (app, first, second) = two_model_test_app();
    let mut changes = app.subscribe_ui_changes();

    let (status, body) =
        post_settings_window(&app, format!("model={second}&model_base={first}")).await;

    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(app.ai.configurations.list().unwrap().1, Some(second));
    assert!(changes.has_changed().unwrap());
    let _ = changes.borrow_and_update();
}

#[tokio::test]
async fn should_not_overwrite_a_setting_changed_elsewhere() {
    let (app, first, second) = two_model_test_app();

    // Edited from "none", but the saved value is now the first profile.
    let (status, body) = post_settings_window(&app, format!("model={second}&model_base=")).await;

    assert_eq!(status, StatusCode::CONFLICT);
    assert!(body.contains("changed elsewhere"), "{body}");
    assert!(body.contains(&format!("\"value\":\"{first}\"")), "{body}");
    assert_eq!(app.ai.configurations.list().unwrap().1, Some(first));
}

#[tokio::test]
async fn should_not_save_a_fortress_persona_for_another_fortress() {
    let app = fortress_settings_test_app();

    let (status, body) =
        post_settings_window(&app, "persona=x&persona_base=&session=old".to_owned()).await;

    assert_eq!(status, StatusCode::CONFLICT);
    assert!(body.contains("fortress changed"), "{body}");
}

#[tokio::test]
async fn should_stream_settings_snapshots_when_a_saved_value_changes() {
    let (app, _, second) = two_model_test_app();
    let response = router(app.clone())
        .oneshot(
            Request::builder()
                .uri("/settings-events")
                .header(header::HOST, HTTP_HOST)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let mut events = response.into_body().into_data_stream();
    let initial = next_event_containing(&mut events, "event: snapshot").await;
    assert!(
        initial.contains("are available when a fortress"),
        "{initial}"
    );

    app.ai.configurations.set_active(Some(&second)).unwrap();
    app.mark_ui_changed();

    next_event_containing(&mut events, &format!("\"model\":{{\"value\":\"{second}\"")).await;
}

#[tokio::test]
async fn should_update_the_main_page_model_after_a_save_elsewhere() {
    let (app, _, second) = two_model_test_app();
    let response = router(app.clone())
        .oneshot(
            Request::builder()
                .uri("/ui-events")
                .header(header::HOST, HTTP_HOST)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let mut events = response.into_body().into_data_stream();

    app.ai.configurations.set_active(Some(&second)).unwrap();
    app.mark_ui_changed();

    let update = next_event_containing(&mut events, "Model: Second").await;
    assert!(update.contains("id=\"active-configuration\" hx-swap-oob=\"outerHTML\""));
}

#[tokio::test]
async fn should_serve_the_settings_page_and_its_script() {
    let app = crate::app::tests::new_for_test();
    for (uri, expected) in [
        ("/settings", "id=\"settings-form\""),
        ("/assets/settings.js", "settings-events"),
    ] {
        let response = router(app.clone())
            .oneshot(
                Request::builder()
                    .uri(uri)
                    .header(header::HOST, HTTP_HOST)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK, "{uri}");
        let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        assert!(String::from_utf8(bytes.to_vec())
            .unwrap()
            .contains(expected));
    }
}
