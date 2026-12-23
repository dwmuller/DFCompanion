use super::*;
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

#[tokio::test]
async fn should_share_saved_theme_across_all_pages() {
    let app = crate::app::tests::new_for_test();
    for theme in ["light", "dark", "light"] {
        if theme == "dark" || app.settings.theme().unwrap() == crate::settings::Theme::Dark {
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
        }
        for page in [
            "/",
            "/knowledge",
            "/ai-configurations",
            "/ai-accounts",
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
            "theme=system",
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
async fn should_render_account_drafts_without_reading_credential_values() {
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
                .uri("/ai-accounts")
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
async fn should_expose_shared_navigation_and_chat_controls_on_their_pages() {
    let app = crate::app::tests::new_for_test();
    for path in [
        "/",
        "/ai-configurations",
        "/ai-accounts",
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
        assert!(html.contains("aria-label=\"Main navigation\""), "{path}");
        assert!(
            html.contains("src=\"/assets/dfcompanion-logo.svg\" alt=\"\""),
            "{path}"
        );
        assert!(html.contains("href=\"/ai-configurations\""), "{path}");
        assert!(html.contains("href=\"/ai-accounts\""), "{path}");
        assert!(html.contains("href=\"/ai-personas\""), "{path}");
        assert!(html.contains("href=\"/knowledge\""), "{path}");
        assert!(
            html.find("<summary>Settings</summary>").unwrap()
                < html.find("<summary>Help</summary>").unwrap(),
            "{path}"
        );
        assert!(!html.contains("<summary>Fortress</summary>"), "{path}");
        assert!(!html.contains("<summary>View</summary>"), "{path}");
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
            assert!(composer[controls_start..].contains("hx-put=\"/api/companion-pause\""));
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
                "show-status",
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
async fn should_label_management_lists_without_redundant_saved_headings() {
    let app = crate::app::tests::new_for_test();
    for (path, title) in [
        ("/ai-configurations", "AI model profiles"),
        ("/ai-accounts", "Provider accounts"),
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
    }
}

#[tokio::test]
async fn should_render_current_persona_selector_for_chat_refresh() {
    let app = crate::app::tests::new_for_test();
    let response = router(app)
        .oneshot(
            Request::builder()
                .uri("/fragments/persona-selector")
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
    assert!(html.contains("Persona:"));
}

#[tokio::test]
async fn should_redirect_direct_management_visits_to_chat() {
    let app = crate::app::tests::new_for_test();
    for (path, expected) in [
        ("/ai-configurations", "/?manage=%2Fai-configurations"),
        ("/ai-personas", "/?manage=%2Fai-personas"),
        ("/ai-keys", "/?manage=%2Fai-keys"),
        (
            "/ai-accounts?open=account-1",
            "/?manage=%2Fai-accounts&open=account-1",
        ),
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
async fn should_ignore_connection_fields_when_editing_a_profile() {
    let app = crate::app::tests::new_for_test();
    let profile = app
        .ai
        .configurations
        .create(
            "Profile",
            genai::adapter::AdapterKind::OpenAI,
            "model",
            "https://example.com/",
            "Be helpful",
        )
        .unwrap();
    let response = router(app.clone())
        .oneshot(
            Request::builder()
                .method("PUT")
                .uri(format!("/fragments/ai-configurations/{}", profile.id))
                .header(header::HOST, HTTP_HOST)
                .header(header::ORIGIN, HTTP_ORIGIN)
                .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
                .body(Body::from("name=Profile&interaction_method=Anthropic&model_id=model&url=https%3A%2F%2Fother.example%2F&context_window_tokens=8192&max_output_tokens=1024"))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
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
async fn should_remove_only_the_profile_row_when_deleting_a_model() {
    let app = crate::app::tests::new_for_test();
    let profile = app
        .ai
        .configurations
        .create(
            "Profile",
            genai::adapter::AdapterKind::OpenAI,
            "model",
            "https://example.com/",
            "Be helpful",
        )
        .unwrap();
    let response = router(app)
        .oneshot(
            Request::builder()
                .method("DELETE")
                .uri(format!("/fragments/ai-configurations/{}", profile.id))
                .header(header::HOST, HTTP_HOST)
                .header(header::ORIGIN, HTTP_ORIGIN)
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
    assert!(html.contains("hx-target=\"closest tr\" hx-swap=\"delete\""));
    assert!(html.contains("hx-target=\"#active-configuration\""));
}

#[tokio::test]
async fn should_create_an_independent_account_via_http() {
    let app = crate::app::tests::new_for_test();
    let response = router(app)
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/fragments/ai-accounts")
                .header(header::HOST, HTTP_HOST)
                .header(header::ORIGIN, HTTP_ORIGIN)
                .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
                .body(Body::from(
                    "name=Test+account&interaction_method=OpenAI&url=https%3A%2F%2Fexample.com%2F",
                ))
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
    assert!(html.contains("Test account"));
    assert!(html.contains("hx-target=\"#new-account\" hx-swap=\"outerHTML\""));
    assert!(html.contains("<tr id=\"new-account\""));
    assert!(html.contains("<tr id=\"account-"));
}

#[tokio::test]
async fn should_keep_the_accessible_add_button_after_saved_account_drafts() {
    let app = crate::app::tests::new_for_test();
    let id = app
        .ai
        .configurations
        .create_account(
            "Example",
            genai::adapter::AdapterKind::OpenAI,
            "https://example.com/",
        )
        .unwrap();
    let response = router(app)
        .oneshot(
            Request::builder()
                .uri("/ai-accounts")
                .header(header::HOST, HTTP_HOST)
                .header("HX-Request", "true")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    let html = String::from_utf8_lossy(&body);
    let account = html.find(&format!("id=\"account-{id}\"")).unwrap();
    let add = html.find("data-management-add").unwrap();
    assert!(account < add);
    assert!(html.contains("title=\"Add a new provider account\""));
    assert!(html.contains("aria-label=\"Add a new provider account\""));
    assert!(!html.contains("hx-post=\"/fragments/ai-accounts\""));
}

#[tokio::test]
async fn should_render_account_editor_and_closed_row_independently() {
    let app = crate::app::tests::new_for_test();
    let id = app
        .ai
        .configurations
        .create_account(
            "Example",
            genai::adapter::AdapterKind::OpenAI,
            "https://example.com/",
        )
        .unwrap();
    for (suffix, expected, expanded) in [
        ("", format!("id=\"account-discovery-{id}\""), "true"),
        (
            "/closed",
            format!("id=\"account-{id}\" class=\"account-row\""),
            "false",
        ),
    ] {
        let response = router(app.clone())
            .oneshot(
                Request::builder()
                    .uri(format!("/fragments/ai-accounts/{id}{suffix}"))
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
        assert!(html.contains(&expected));
        assert!(html.contains(&format!(
            "class=\"row-disclosure\" aria-expanded=\"{expanded}\""
        )));
        assert!(!html.contains("View / edit"));
        if expanded == "true" {
            assert!(html.contains("aria-expanded=\"true\" data-editor-close"));
        }
    }
}

#[tokio::test]
async fn should_update_account_settings_without_replacing_key_section() {
    let app = crate::app::tests::new_for_test();
    let id = app
        .ai
        .configurations
        .create_account(
            "Example",
            genai::adapter::AdapterKind::OpenAI,
            "https://example.com/",
        )
        .unwrap();
    let response = router(app)
        .oneshot(
            Request::builder()
                .method("PUT")
                .uri(format!("/fragments/ai-accounts/{id}/settings"))
                .header(header::HOST, HTTP_HOST)
                .header(header::ORIGIN, HTTP_ORIGIN)
                .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
                .body(Body::from("name=Renamed&interaction_method=OpenAI&url=https%3A%2F%2Fexample.com%2F&original_method=OpenAI&original_url=https%3A%2F%2Fexample.com%2F&discovery_url=&discovery_protocol="))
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
    assert!(html.contains(&format!("id=\"account-connection-{id}\"")));
    assert!(html.contains(&format!("hx-target=\"#account-header-{id}\"")));
    assert!(html.contains("Renamed"));
    assert!(html.contains(&format!("id=\"account-discovery-{id}\"")));
    assert!(!html.contains(&format!("id=\"account-key-section-{id}\"")));
    assert!(!html.contains(&format!("id=\"account-model-{id}\"")));
}

#[tokio::test]
async fn should_save_account_connection_and_discovery_together() {
    let app = crate::app::tests::new_for_test();
    let id = app
        .ai
        .configurations
        .create_account(
            "Example",
            genai::adapter::AdapterKind::OpenAI,
            "https://example.com/",
        )
        .unwrap();
    let response = router(app.clone())
        .oneshot(
            Request::builder().method("PUT")
                .uri(format!("/fragments/ai-accounts/{id}/settings"))
                .header(header::HOST, HTTP_HOST).header(header::ORIGIN, HTTP_ORIGIN)
                .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
                .body(Body::from("name=Renamed&interaction_method=OpenAI&url=https%3A%2F%2Fexample.com%2F&original_method=OpenAI&original_url=https%3A%2F%2Fexample.com%2F&discovery_url=https%3A%2F%2Fexample.com%2Fv1%2Fmodels&discovery_protocol=OpenAI"))
                .unwrap(),
        ).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let accounts = app.ai.configurations.list_accounts().unwrap();
    let account = accounts.iter().find(|account| account.id == id).unwrap();
    assert_eq!(account.name, "Renamed");
    assert_eq!(
        account.discovery.as_ref().unwrap().url,
        "https://example.com/v1/models"
    );
}

#[tokio::test]
async fn should_leave_account_unchanged_when_discovery_validation_fails() {
    let app = crate::app::tests::new_for_test();
    let id = app
        .ai
        .configurations
        .create_account(
            "Example",
            genai::adapter::AdapterKind::OpenAI,
            "https://example.com/",
        )
        .unwrap();
    let response = router(app.clone())
        .oneshot(
            Request::builder().method("PUT")
                .uri(format!("/fragments/ai-accounts/{id}/settings"))
                .header(header::HOST, HTTP_HOST).header(header::ORIGIN, HTTP_ORIGIN)
                .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
                .body(Body::from("name=Renamed&interaction_method=OpenAI&url=https%3A%2F%2Fexample.com%2F&original_method=OpenAI&original_url=https%3A%2F%2Fexample.com%2F&discovery_url=https%3A%2F%2Fother.example%2Fmodels&discovery_protocol=OpenAI"))
                .unwrap(),
        ).await.unwrap();
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    let accounts = app.ai.configurations.list_accounts().unwrap();
    let account = accounts.iter().find(|account| account.id == id).unwrap();
    assert_eq!(account.name, "Example");
    assert!(account.discovery.is_none());
}

#[tokio::test]
async fn should_keep_approved_external_discovery_when_renaming_an_account() {
    let app = crate::app::tests::new_for_test();
    let id = app
        .ai
        .configurations
        .create_account(
            "Example",
            genai::adapter::AdapterKind::OpenAI,
            "https://example.com/",
        )
        .unwrap();
    crate::ai_config::tests::set_account_discovery_override(
        &app.ai.configurations,
        &id,
        "https://other.example/models",
        Some(genai::adapter::AdapterKind::OpenAI),
        true,
        true,
        None,
    )
    .unwrap();
    let response = router(app.clone())
        .oneshot(
            Request::builder().method("PUT")
                .uri(format!("/fragments/ai-accounts/{id}/settings"))
                .header(header::HOST, HTTP_HOST).header(header::ORIGIN, HTTP_ORIGIN)
                .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
                .body(Body::from("name=Renamed&interaction_method=OpenAI&url=https%3A%2F%2Fexample.com%2F&original_method=OpenAI&original_url=https%3A%2F%2Fexample.com%2F&discovery_url=https%3A%2F%2Fother.example%2Fmodels&discovery_protocol=OpenAI"))
                .unwrap(),
        ).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let accounts = app.ai.configurations.list_accounts().unwrap();
    let account = accounts.iter().find(|account| account.id == id).unwrap();
    assert_eq!(account.name, "Renamed");
    assert_eq!(
        account.discovery.as_ref().unwrap().url,
        "https://other.example/models"
    );
}

#[tokio::test]
async fn should_reject_stale_combined_account_settings_without_saving_either_change() {
    let app = crate::app::tests::new_for_test();
    let id = app
        .ai
        .configurations
        .create_account(
            "Example",
            genai::adapter::AdapterKind::OpenAI,
            "https://example.com/",
        )
        .unwrap();
    crate::ai_config::tests::update_account(
        &app.ai.configurations,
        &id,
        "Example",
        genai::adapter::AdapterKind::OpenAI,
        "https://new.example/",
        true,
        None,
    )
    .unwrap();
    let response = router(app.clone())
        .oneshot(
            Request::builder().method("PUT")
                .uri(format!("/fragments/ai-accounts/{id}/settings"))
                .header(header::HOST, HTTP_HOST).header(header::ORIGIN, HTTP_ORIGIN)
                .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
                .body(Body::from("name=Renamed&interaction_method=OpenAI&url=https%3A%2F%2Fexample.com%2F&original_method=OpenAI&original_url=https%3A%2F%2Fexample.com%2F&discovery_url=https%3A%2F%2Fexample.com%2Fmodels&discovery_protocol=OpenAI"))
                .unwrap(),
        ).await.unwrap();
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    let accounts = app.ai.configurations.list_accounts().unwrap();
    let account = accounts.iter().find(|account| account.id == id).unwrap();
    assert_eq!(account.name, "Example");
    assert_eq!(account.url, "https://new.example/");
    assert!(account.discovery.is_none());
}

#[tokio::test]
async fn should_select_a_global_persona_via_http() {
    let app = crate::app::tests::new_for_test();
    let persona_id = app
        .ai
        .configurations
        .create_persona("Chronicler", "Write as a careful chronicler.")
        .unwrap();
    let response = router(app.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/ai-personas/global")
                .header(header::HOST, HTTP_HOST)
                .header(header::ORIGIN, HTTP_ORIGIN)
                .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
                .body(Body::from(format!("id={persona_id}")))
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        app.ai.configurations.list_personas().unwrap().1.as_deref(),
        Some(persona_id.as_str())
    );
}

#[tokio::test]
async fn should_select_global_persona_from_navigation_without_replacing_editors() {
    let app = crate::app::tests::new_for_test();
    let id = app
        .ai
        .configurations
        .create_persona("Chronicler", "Record events.")
        .unwrap();
    let response = router(app.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/fragments/navigation/personas")
                .header(header::HOST, HTTP_HOST)
                .header(header::ORIGIN, HTTP_ORIGIN)
                .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
                .body(Body::from(format!("id={id}")))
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
    assert!(html.contains("aria-label=\"Selected\">✓</span> Chronicler"));
    assert!(html.contains("hx-target=\"#persona-selector\""));
    assert!(!html.contains("hx-target=\"#global-persona\""));
    assert!(!html.contains("hx-target=\"#personas-page\""));
    assert_eq!(
        app.ai.configurations.list_personas().unwrap().1.as_deref(),
        Some(id.as_str())
    );
}

#[tokio::test]
async fn should_show_none_and_reject_an_unknown_global_persona_in_navigation() {
    let app = crate::app::tests::new_for_test();
    let response = router(app.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/fragments/navigation/personas")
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
    assert!(html.contains("aria-label=\"Selected\">✓</span> None"));
    assert!(html.contains("role=\"alert\""));
    assert_eq!(
        app.ai.configurations.list_personas().unwrap().1.as_deref(),
        Some("builtin-default")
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
async fn should_open_the_selected_provider_account_from_its_navigation_link() {
    let app = crate::app::tests::new_for_test();
    let id = app
        .ai
        .configurations
        .create_account(
            "Example",
            genai::adapter::AdapterKind::OpenAI,
            "https://example.com/",
        )
        .unwrap();
    let response = router(app.clone())
        .oneshot(
            Request::builder()
                .uri("/fragments/navigation/accounts")
                .header(header::HOST, HTTP_HOST)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let menu = String::from_utf8(
        to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap()
            .to_vec(),
    )
    .unwrap();
    assert!(menu.contains(&format!(
        "href=\"/ai-accounts?open={id}#account-{id}\">Example…</a>"
    )));
    let response = router(app)
        .oneshot(
            Request::builder()
                .uri(format!("/ai-accounts?open={id}"))
                .header(header::HOST, HTTP_HOST)
                .header("HX-Request", "true")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let page = String::from_utf8(
        to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap()
            .to_vec(),
    )
    .unwrap();
    let document = scraper::Html::parse_fragment(&page);
    assert_eq!(
        document
            .select(
                &scraper::Selector::parse(&format!(
                    "#account-{id} > form[data-draft-form] > details[open]"
                ))
                .unwrap()
            )
            .count(),
        1
    );
}

#[tokio::test]
async fn should_select_model_from_navigation_and_update_the_quick_selector() {
    let app = crate::app::tests::new_for_test();
    let account = app
        .ai
        .configurations
        .create_account(
            "Example",
            genai::adapter::AdapterKind::OpenAI,
            "https://example.com/",
        )
        .unwrap();
    let profile = crate::ai_config::tests::create_model_for_account(
        &app.ai.configurations,
        &account,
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
async fn should_create_a_persona_from_the_persona_text_form_field() {
    let app = crate::app::tests::new_for_test();
    let response = router(app.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/ai-personas")
                .header(header::HOST, HTTP_HOST)
                .header(header::ORIGIN, HTTP_ORIGIN)
                .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
                .body(Body::from(
                    "name=Chronicler&persona_text=Write+as+a+careful+chronicler.",
                ))
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::OK);
    let personas = app.ai.configurations.list_personas().unwrap().0;
    assert!(personas.iter().any(|persona| {
        persona.name == "Chronicler" && persona.persona_text == "Write as a careful chronicler."
    }));
}

#[tokio::test]
async fn should_return_an_inline_error_without_replacing_a_persona_creation_draft() {
    let app = crate::app::tests::new_for_test();
    let response = router(app)
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/ai-personas")
                .header(header::HOST, HTTP_HOST)
                .header(header::ORIGIN, HTTP_ORIGIN)
                .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
                .header("HX-Request", "true")
                .body(Body::from("name=+&persona_text=Keep+this+draft"))
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    let html = String::from_utf8_lossy(&body);
    assert!(html.contains("hx-target=\"#persona-create-error\""));
    assert!(html.contains("Persona name must contain"));
    assert!(!html.contains("<main"));
}

#[tokio::test]
async fn should_update_a_persona_from_the_persona_text_form_field() {
    let app = crate::app::tests::new_for_test();
    let persona_id = app
        .ai
        .configurations
        .create_persona("Chronicler", "Write as a careful chronicler.")
        .unwrap();
    let response = router(app.clone())
        .oneshot(
            Request::builder()
                .method("PUT")
                .uri(format!("/ai-personas/{persona_id}"))
                .header(header::HOST, HTTP_HOST)
                .header(header::ORIGIN, HTTP_ORIGIN)
                .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
                .body(Body::from(
                    "name=Chronicler&persona_text=Write+in+a+concise+style.",
                ))
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        response
            .headers()
            .get(header::REFERRER_POLICY)
            .and_then(|value| value.to_str().ok()),
        Some("no-referrer")
    );
    let html = String::from_utf8(
        to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap()
            .to_vec(),
    )
    .unwrap();
    assert!(html.contains("<details data-editor open>"));
    assert!(html.contains("Write in a concise style."));
    let personas = app.ai.configurations.list_personas().unwrap().0;
    assert!(personas.iter().any(|persona| {
        persona.id == persona_id && persona.persona_text == "Write in a concise style."
    }));
}

#[tokio::test]
async fn should_show_invalid_key_error_in_key_section_without_replacing_drafts() {
    let app = crate::app::tests::new_for_test();
    let id = app
        .ai
        .configurations
        .create_account(
            "Account",
            genai::adapter::AdapterKind::OpenAI,
            "https://example.com/",
        )
        .unwrap();
    let response = router(app)
        .oneshot(
            Request::builder()
                .method("PUT")
                .uri(format!("/fragments/ai-accounts/{id}/key"))
                .header(header::HOST, HTTP_HOST)
                .header(header::ORIGIN, HTTP_ORIGIN)
                .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
                .body(Body::from("api_key=+++"))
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
    assert!(html.contains(&format!("id=\"account-error-{id}-key\"")));
    assert!(html.contains("hx-swap-oob"));
    assert!(!html.contains("<form"));
}

#[tokio::test]
async fn should_create_a_model_with_selected_account_and_token_settings() {
    let app = crate::app::tests::new_for_test();
    let id = app
        .ai
        .configurations
        .create_account(
            "Account",
            genai::adapter::AdapterKind::OpenAI,
            "https://example.com/",
        )
        .unwrap();
    let response = router(app.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/fragments/ai-configurations/new")
                .header(header::HOST, HTTP_HOST)
                .header(header::ORIGIN, HTTP_ORIGIN)
                .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
                .body(Body::from(format!("account_id={id}&name=Profile&model_id=test-model&context_window_tokens=16384&max_output_tokens=2048&reasoning_mode=low")))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let profile = app.ai.configurations.list().unwrap().0.pop().unwrap();
    assert_eq!(profile.context_window_tokens, 16384);
    assert_eq!(profile.max_output_tokens, 2048);
    assert_eq!(
        app.ai
            .configurations
            .account_name_for_profile(&profile.id)
            .unwrap(),
        "Account"
    );
}

#[tokio::test]
async fn should_offer_existing_accounts_when_opening_the_new_model_form() {
    let app = crate::app::tests::new_for_test();
    app.ai
        .configurations
        .create_account(
            "Example",
            genai::adapter::AdapterKind::OpenAI,
            "https://example.com/",
        )
        .unwrap();
    let response = router(app)
        .oneshot(
            Request::builder()
                .uri("/fragments/ai-configurations/new")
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
    assert!(html.contains("name=\"account_id\""));
    assert!(html.contains("Example"));
    assert!(!html.contains("name=\"url\""));
}

#[tokio::test]
async fn should_reject_stale_account_discovery_form() {
    let app = crate::app::tests::new_for_test();
    let id = app
        .ai
        .configurations
        .create_account(
            "Account",
            genai::adapter::AdapterKind::OpenAI,
            "https://example.com/",
        )
        .unwrap();
    crate::ai_config::tests::update_account(
        &app.ai.configurations,
        &id,
        "Account",
        genai::adapter::AdapterKind::OpenAI,
        "https://other.example/",
        true,
        None,
    )
    .unwrap();
    let response = router(app)
        .oneshot(
            Request::builder()
                .method("PUT")
                .uri(format!("/fragments/ai-accounts/{id}/settings"))
                .header(header::HOST, HTTP_HOST)
                .header(header::ORIGIN, HTTP_ORIGIN)
                .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
                .body(Body::from("name=Account&interaction_method=OpenAI&url=https%3A%2F%2Fexample.com%2F&discovery_url=https%3A%2F%2Fcatalog.example%2Fmodels&discovery_protocol=OpenAI&confirm_external=yes&original_method=OpenAI&original_url=https%3A%2F%2Fexample.com%2F"))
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
    assert!(html.contains("changed while this form was open"));
    assert!(html.contains(&format!("id=\"account-error-{id}-settings\"")));
    assert!(html.contains("hx-swap-oob"));
}

#[tokio::test]
async fn should_reject_deleting_an_account_in_use_via_http() {
    let app = crate::app::tests::new_for_test();
    let id = app
        .ai
        .configurations
        .create_account(
            "Account",
            genai::adapter::AdapterKind::OpenAI,
            "https://example.com/",
        )
        .unwrap();
    crate::ai_config::tests::create_model_for_account(
        &app.ai.configurations,
        &id,
        "Profile",
        "model",
    )
    .unwrap();
    let response = router(app)
        .oneshot(
            Request::builder()
                .method("DELETE")
                .uri(format!("/fragments/ai-accounts/{id}"))
                .header(header::HOST, HTTP_HOST)
                .header(header::ORIGIN, HTTP_ORIGIN)
                .body(Body::empty())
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
    assert!(html.contains("model profiles"));
    assert!(html.contains("hx-swap-oob"));
}

#[tokio::test]
async fn should_reject_cross_origin_account_creation() {
    let app = crate::app::tests::new_for_test();
    let response = router(app.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/fragments/ai-accounts")
                .header(header::HOST, HTTP_HOST)
                .header(header::ORIGIN, "https://other.example")
                .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
                .body(Body::from(
                    "name=Account&interaction_method=OpenAI&url=https%3A%2F%2Fexample.com%2F",
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    assert!(app.ai.configurations.list_accounts().unwrap().is_empty());
}

#[tokio::test]
async fn should_create_another_model_using_an_existing_account() {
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
                .uri(format!(
                    "/fragments/ai-configurations/{}/shared-model",
                    first.id
                ))
                .header(header::HOST, HTTP_HOST)
                .header(header::ORIGIN, HTTP_ORIGIN)
                .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
                .body(Body::from("name=Second&model_id=second-model"))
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
    assert!(html.contains("second-model"));
    assert!(html.contains("<td>First<span class=\"model-secondary\">"));
}

#[tokio::test]
async fn should_show_duplicate_errors_at_the_duplicate_form() {
    let app = crate::app::tests::new_for_test();
    let profile = app
        .ai
        .configurations
        .create(
            "First",
            genai::adapter::AdapterKind::OpenAI,
            "first-model",
            "https://example.com/",
            "Be helpful",
        )
        .unwrap();
    let response = router(app)
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!(
                    "/fragments/ai-configurations/{}/shared-model",
                    profile.id
                ))
                .header(header::HOST, HTTP_HOST)
                .header(header::ORIGIN, HTTP_ORIGIN)
                .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
                .body(Body::from("name=First&model_id=second-model"))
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
    assert!(html.contains(&format!(
        "id=\"{}-duplicate-configuration-form-error\"",
        profile.id
    )));
    assert!(html.contains("role=\"alert\""));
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
async fn should_discover_openai_models_for_an_anthropic_chat_account() {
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
    let account_id = app.ai.configurations.list_accounts().unwrap()[0].id.clone();
    let service = router(app.clone());
    let settings = service
        .clone()
        .oneshot(
            Request::builder()
                .method("PUT")
                .uri(format!(
                    "/fragments/ai-accounts/{}/settings",
                    account_id
                ))
                .header(header::HOST, HTTP_HOST)
                .header(header::ORIGIN, HTTP_ORIGIN)
                .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
                .body(Body::from(format!(
                    "name=DeepSeek&interaction_method=Anthropic&url=http%3A%2F%2F{address}%2Fanthropic&discovery_url=http%3A%2F%2F{address}%2Fv1%2Fmodels&discovery_protocol=OpenAI&original_method=Anthropic&original_url=http%3A%2F%2F{address}%2Fanthropic"
                )))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(settings.status(), StatusCode::OK);
    let response = service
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
    assert!(html.contains("id=\"chat-send\""));
    assert!(!html.contains("title=\"Send message\" disabled"));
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
fn list_items_maps_summaries_and_marks_the_active_configuration() {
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
        },
    ]
    .into_iter()
    .map(|c| ConfigurationListItem::from_configuration(&c, c.name.clone(), false))
    .collect::<Vec<_>>();

    let list = templates::render_configuration_summary(&items[1]).expect("row should render");
    let selector = templates::render_active_configuration(&items, Some("test-id-1"), false)
        .expect("selector should render");
    let menu = templates::render_navigation_models(&items, Some("test-id-1"), "")
        .expect("menu should render");

    assert!(list.contains("Test configuration 2"));
    assert!(list.contains("OpenAI"));
    assert!(selector.contains("Model: Test configuration 1"));
    assert!(menu.contains("aria-label=\"Selected\">✓</span> Test configuration 1"));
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
        assert!(html.contains("Choose a provider account"));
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
        .create_account(
            "Account",
            genai::adapter::AdapterKind::OpenAI,
            "https://example.com/",
        )
        .unwrap();
    app.ai
        .configurations
        .save_account_api_key(&id, "sentinel-must-not-render")
        .unwrap();
    app.ai.configurations.delete_account(&id).unwrap();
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
    assert!(html.contains("Unassigned key"));
    assert!(html.contains(&id));
    assert!(html.contains("Delete API key"));
    assert!(!html.contains("sentinel-must-not-render"));
    assert!(!html.contains("name=\"api_key\""));
}

#[tokio::test]
async fn should_update_only_the_selected_credential_row_after_saving_a_key() {
    let app = crate::app::tests::new_for_test();
    let id = app
        .ai
        .configurations
        .create_account(
            "Account",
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
                .uri("/conversation.md?status=true&diagnostic=true&tracing=true")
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
async fn should_filter_and_group_copied_notifications_when_kinds_are_hidden() {
    let app = crate::app::tests::new_for_test();
    for (kind, text) in [
        (DisplayMessageKind::User, "first"),
        (DisplayMessageKind::Status, "hidden"),
        (DisplayMessageKind::User, "second"),
        (DisplayMessageKind::Warning, "warning"),
        (DisplayMessageKind::User, "third"),
    ] {
        app.notifier().notify(DisplayMessage::new(kind, text));
    }

    let response = router(app)
        .oneshot(
            Request::builder()
                .uri("/conversation.md?status=false&diagnostic=false")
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
        "**You:**\n\nfirst\n\nsecond\n\n**Warning:**\n\nwarning\n\n**You:**\n\nthird"
    );
}

#[tokio::test]
async fn should_show_a_new_group_in_copied_notifications_when_a_filter_is_enabled() {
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
                .uri("/conversation.md?status=true")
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
            "**Automatic prompt:**\n\n*No player message.*\n\n*Check in.*\n\n**Companion:**\n\nAnswer"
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
    assert!(!initial_status.contains("AI processing is blocked"));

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

    let blocked_status =
        next_event_containing(&mut status_events, "AI processing is blocked").await;
    assert!(blocked_status.contains("id=\"chat-state\""));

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
    assert!(!idle_status.contains("AI processing is blocked"));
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
