use super::*;

#[tokio::test]
async fn should_classify_known_dispatch_failures_without_changing_tool_responses() {
    let game = game_state_with(LifecycleState::Unreachable);
    for (name, arguments, category) in [
        (
            "get_fortress_overview",
            json!({"unexpected": "private value"}),
            ToolFailureCategory::InvalidArguments,
        ),
        (
            "get_fortress_overview",
            json!({}),
            ToolFailureCategory::FortressUnavailable,
        ),
        (
            "private_unknown_tool",
            json!({}),
            ToolFailureCategory::UnknownTool,
        ),
        (
            "tool_help",
            json!({}),
            ToolFailureCategory::InvalidArguments,
        ),
        (
            "tool_help",
            json!({"name": "private_unknown_tool"}),
            ToolFailureCategory::UnknownTool,
        ),
        (
            "read_note",
            json!({"id": "n1"}),
            ToolFailureCategory::UnavailableContext,
        ),
    ] {
        let output = execute_classified(&game, name, arguments.clone()).await;
        assert_eq!(output.error_category, Some(category));
        assert_eq!(output.text, execute_named(&game, name, arguments).await);
        let payload: Value = serde_json::from_str(&output.text).unwrap();
        assert_eq!(payload.as_object().unwrap().len(), 1);
        assert!(payload["error"].is_string());
    }
    let opaque = ToolOutput::from_result(Err("private opaque error".to_owned()));
    assert_eq!(opaque.error_category, Some(ToolFailureCategory::Unknown));
}

#[test]
fn should_not_expose_knowledge_creation_to_the_companion() {
    let base = KnowledgeBase::load(None).unwrap();
    assert!(execute_knowledge(&base, "create_knowledge", json!({})).is_none());
    assert!(!registry()
        .iter()
        .any(|spec| spec.name == "create_knowledge"));
}

#[test]
fn should_expose_live_article_override_through_knowledge_tools() {
    let root = std::env::temp_dir().join(format!("dfcompanion-kb-tools-{}", rand::random::<u64>()));
    let base = KnowledgeBase::load(Some(root.clone())).unwrap();
    std::fs::write(
        root.join("articles").join("death-announcements.md"),
        "+++\ntitle = \"External death reference\"\nsources = [\"Test source\"]\n+++\n\nQuarryspecific replacement.\n",
    )
    .unwrap();
    assert!(base.refresh().unwrap().is_empty());

    let search: Value = serde_json::from_str(
        &execute_knowledge(
            &base,
            "search_knowledge",
            json!({"query": "quarryspecific"}),
        )
        .unwrap(),
    )
    .unwrap();
    let article: Value = serde_json::from_str(
        &execute_knowledge(
            &base,
            "read_knowledge",
            json!({"id": "death-announcements"}),
        )
        .unwrap(),
    )
    .unwrap();
    assert_eq!(search["articles"][0]["id"], "death-announcements");
    assert_eq!(article["text"], "Quarryspecific replacement.");
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn should_classify_local_tool_argument_failures_before_losing_error_structure() {
    let mut workspace = NoteWorkspace::new(
        crate::notes::Notes::default(),
        std::sync::Arc::new(std::sync::atomic::AtomicU64::new(1)),
    );
    let note = execute_note_classified(&mut workspace, "read_note", json!({})).unwrap();
    assert_eq!(
        note.error_category,
        Some(ToolFailureCategory::InvalidArguments)
    );
    let unknown_note =
        execute_note_classified(&mut workspace, "read_note", json!({"id": "missing"})).unwrap();
    assert_eq!(
        unknown_note.error_category,
        Some(ToolFailureCategory::Unknown)
    );
    let base = KnowledgeBase::load(None).unwrap();
    let knowledge = execute_knowledge_classified(&base, "read_knowledge", json!({})).unwrap();
    assert_eq!(
        knowledge.error_category,
        Some(ToolFailureCategory::InvalidArguments)
    );
}
use crate::game_state::{LifecycleState, LifecycleStatus};
use crate::notifications::{NotificationHistory, Notifier};

#[test]
fn should_read_staged_note_changes_within_the_same_turn() {
    let allocator = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(1));
    let mut notes = NoteWorkspace::new(crate::notes::Notes::default(), allocator);
    execute_note(&mut notes, "create_note", json!({"text": "first"})).unwrap();
    execute_note(
        &mut notes,
        "edit_note",
        json!({"id": "n1", "text": "second"}),
    )
    .unwrap();

    let result = execute_note(&mut notes, "read_note", json!({"id": "n1"})).unwrap();

    assert_eq!(
        serde_json::from_str::<Value>(&result).unwrap()["text"],
        "second"
    );
}

#[test]
fn should_reject_note_tool_changes_to_player_notes() {
    use crate::notes::{Note, NoteSource};
    let notes = crate::notes::tests::from_records(vec![Note::new(
        "n1".into(),
        "player".into(),
        NoteSource::Player,
    )
    .unwrap()])
    .unwrap();
    let mut workspace = NoteWorkspace::new(
        notes,
        std::sync::Arc::new(std::sync::atomic::AtomicU64::new(2)),
    );

    let result = execute_note(&mut workspace, "delete_note", json!({"id": "n1"})).unwrap();

    assert!(serde_json::from_str::<Value>(&result).unwrap()["error"].is_string());
}

#[test]
fn should_append_and_return_bounded_unicode_tail_and_search_excerpts() {
    use crate::notes::{Notes, FORT_HISTORY_ID};
    let mut workspace = NoteWorkspace::new(
        Notes::with_fort_history(),
        std::sync::Arc::new(std::sync::atomic::AtomicU64::new(1)),
    );
    let text = format!("{}end", "\u{e9}".repeat(1100));
    let appended = execute_note(
        &mut workspace,
        "append_note",
        json!({"id": FORT_HISTORY_ID, "text": text}),
    )
    .unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(&appended).unwrap()["append_only"],
        true
    );
    let tail: Value = serde_json::from_str(
        &execute_note(
            &mut workspace,
            "read_note",
            json!({"id": FORT_HISTORY_ID, "tail": true}),
        )
        .unwrap(),
    )
    .unwrap();
    assert_eq!(tail["text"].as_str().unwrap().chars().count(), 1000);
    assert!(tail["text"].as_str().unwrap().ends_with("end"));
    assert_eq!(tail["offset"], 103);
    assert_eq!(tail["total_chars"], 1103);
    assert_eq!(tail["truncated"], true);
    assert!(tail["next_offset"].is_null());
    let search: Value = serde_json::from_str(
        &execute_note(&mut workspace, "search_notes", json!({"query": "end"})).unwrap(),
    )
    .unwrap();
    assert!(search["notes"][0]["excerpt"]
        .as_str()
        .unwrap()
        .ends_with("end"));
    assert_eq!(search["notes"][0]["offset"], 903);
    assert_eq!(search["notes"][0]["truncated"], true);
    let invalid: Value = serde_json::from_str(
        &execute_note(
            &mut workspace,
            "read_note",
            json!({"id": FORT_HISTORY_ID, "tail": true, "offset": 0}),
        )
        .unwrap(),
    )
    .unwrap();
    assert!(invalid["error"].is_string());
}

/// A `GameState` with the given loading state. The watch sender is dropped,
/// but a receiver still reads back the last value it held.
fn game_state_with(state: LifecycleState) -> GameState {
    let lifecycle = tokio::sync::watch::channel(LifecycleStatus {
        state,
        fortress_name: None,
        session_id: None,
        fortress_persona_id: None,
    })
    .1;
    GameState::new(Notifier::new(NotificationHistory::new()), lifecycle)
}

fn game_state() -> GameState {
    game_state_with(LifecycleState::MapLoaded)
}

#[tokio::test]
async fn unknown_tools_are_reported_as_errors() {
    let result = execute_named(&game_state(), "nope", json!({})).await;
    assert!(result.contains("Unknown tool: nope"));
}

#[tokio::test]
async fn tools_are_gated_until_a_fortress_is_loaded() {
    for state in [
        LifecycleState::Unreachable,
        LifecycleState::Initialized,
        LifecycleState::WorldLoaded,
    ] {
        let result =
            execute_named(&game_state_with(state), "get_fortress_overview", json!({})).await;
        assert_eq!(
            serde_json::from_str::<Value>(&result).unwrap()["error"],
            NO_FORTRESS_LOADED,
            "a tool call with state {state:?} should be gated"
        );
    }
}

#[tokio::test]
async fn bad_arguments_are_reported_before_the_fortress_gate() {
    // A bad argument still gets its own error even with no fortress loaded,
    // because arguments are validated before the gate.
    let game = game_state_with(LifecycleState::Unreachable);
    let result = execute_named(&game, "list_residents", json!({"query": "dwarf"})).await;
    let error = serde_json::from_str::<Value>(&result).unwrap()["error"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    assert!(!error.is_empty() && error != NO_FORTRESS_LOADED, "{error}");
}

#[test]
fn definitions_have_strict_schemas() {
    let definitions = definitions();
    assert!(definitions.len() >= 8);
    for definition in definitions {
        assert_eq!(definition.schema.unwrap()["additionalProperties"], false);
    }
}

#[test]
fn exposed_definitions_should_use_short_descriptions_and_offer_help() {
    let definitions = definitions();
    let work_orders = definitions
        .iter()
        .find(|definition| definition.name == ToolName::Custom("list_work_orders".to_owned()))
        .unwrap();
    let help = definitions
        .iter()
        .find(|definition| definition.name == ToolName::Custom("tool_help".to_owned()))
        .unwrap();

    assert!(work_orders.description.as_deref().unwrap().len() < 200);
    assert!(help.schema.as_ref().unwrap()["required"] == json!(["name"]));
}

#[test]
fn should_include_uncertainty_guidance_in_exposed_note_tools() {
    let definitions = definitions();
    for (name, expected_text_guidance) in [
        ("create_note", "label uncertainties"),
        ("edit_note", "inferences"),
    ] {
        let definition = definitions
            .iter()
            .find(|definition| definition.name == ToolName::Custom(name.to_owned()))
            .unwrap();
        let description = definition.description.as_deref().unwrap();
        assert!(description.contains("uncertain") || description.contains("uncertainty"));
        assert!(
            definition.schema.as_ref().unwrap()["properties"]["text"]["description"]
                .as_str()
                .unwrap()
                .contains(expected_text_guidance)
        );
    }
}

#[test]
fn should_disclose_unprepared_fish_in_exposed_food_summary() {
    let definitions = definitions();
    let definition = definitions
        .iter()
        .find(|definition| definition.name == ToolName::Custom("get_food_drink_summary".to_owned()))
        .unwrap();
    assert!(definition
        .description
        .as_deref()
        .unwrap()
        .contains("raw fish that cannot be eaten as-is"));
}

#[test]
fn should_explain_deity_roster_scope_and_paging_in_tool_guidance() {
    let definitions = definitions();
    let definition = definitions
        .iter()
        .find(|definition| definition.name == ToolName::Custom("list_deities".to_owned()))
        .unwrap();
    let description = definition.description.as_deref().unwrap();
    assert!(description.contains("selected deity's worshipper roster"));
    let help = describe_tool("list_deities").unwrap();
    assert!(help.contains("residents can worship multiple deities"));
    assert!(help.contains("not a devotion category"));
    assert!(help.contains("next_worshippers_offset"));
    assert!(is_inspection_tool("list_deities"));
}

#[tokio::test]
async fn should_reject_invalid_deity_filters_before_contacting_the_game() {
    let game = game_state_with(LifecycleState::Unreachable);
    for arguments in [
        json!({"worshippers_offset": 0}),
        json!({"worshippers_limit": 1}),
        json!({"deity_id": -1}),
        json!({"unit_id": -1}),
        json!({"min_link_strength": -1}),
        json!({"limit": 0}),
        json!({"limit": 51}),
        json!({"offset": 5001}),
        json!({"deity_id": 200, "worshippers_offset": 5001}),
        json!({"deity_id": 200, "worshippers_limit": 51}),
        json!({"min_worshippers": 5001}),
        json!({"unexpected": true}),
    ] {
        let output = execute_classified(&game, "list_deities", arguments.clone()).await;
        assert_eq!(
            output.error_category,
            Some(ToolFailureCategory::InvalidArguments),
            "{arguments}"
        );
    }
    let output = execute_classified(&game, "list_deities", json!({})).await;
    assert_eq!(
        output.error_category,
        Some(ToolFailureCategory::FortressUnavailable)
    );
}

#[test]
fn should_expose_candidate_skill_coverage_and_eligibility_limits() {
    let definitions = definitions();
    let definition = definitions
        .iter()
        .find(|definition| definition.name == ToolName::Custom("find_candidates".to_owned()))
        .unwrap();
    let description = definition.description.as_deref().unwrap();
    assert!(description.contains("ALL filters"));
    assert!(description.contains("does not establish job eligibility"));
    let properties = &definition.schema.as_ref().unwrap()["properties"];
    let minimum = properties["min_skill_level"]["description"]
        .as_str()
        .unwrap();
    assert!(minimum.contains("default 1"));
    assert!(minimum.contains("Level 0 still requires a matching stored record"));
    assert!(properties["skill_class"]["description"]
        .as_str()
        .unwrap()
        .contains("Omit skill and skill_class"));
    assert!(properties["skill"]["description"]
        .as_str()
        .unwrap()
        .contains("also matching skill_class"));

    let help = describe_tool("find_candidates").unwrap();
    assert!(
        help.contains("Missing skills or an empty result do not prove inability or ineligibility")
    );
    assert!(help.contains("check labor permissions and other job requirements separately"));
    assert!(help.contains("do not establish availability, eligibility or essentiality"));
    assert!(properties["skill_key"]["description"]
        .as_str()
        .unwrap()
        .contains("Exact"));
    assert!(properties["coverage_labor"]["description"]
        .as_str()
        .unwrap()
        .contains("does not filter"));
}

#[test]
fn should_keep_every_short_description_untruncated() {
    let violations: Vec<String> = definitions()
        .iter()
        .filter_map(|definition| {
            let description = definition.description.as_deref().unwrap();
            (description.ends_with("...") || description.len() > SHORT_DESCRIPTION_LIMIT).then(
                || {
                    format!(
                        "{:?} ({} bytes): {description}",
                        definition.name,
                        description.len()
                    )
                },
            )
        })
        .collect();
    assert!(
        violations.is_empty(),
        "short descriptions exceed the {SHORT_DESCRIPTION_LIMIT}-byte limit or were truncated:\n{}",
        violations.join("\n")
    );
}

#[test]
fn should_explain_internal_production_ids_in_exposed_tool_descriptions() {
    let definitions = definitions();
    for name in [
        "list_work_orders",
        "list_stockpiles",
        "list_workshops",
        "diagnose_production_block",
    ] {
        let definition = definitions
            .iter()
            .find(|definition| definition.name == ToolName::Custom(name.to_owned()))
            .unwrap();
        let description = definition.description.as_deref().unwrap();
        assert!(description.contains("IDs are internal"), "{name}");
        assert!(description.contains("players"), "{name}");
    }
}

#[tokio::test]
async fn tool_help_should_work_without_a_loaded_fortress() {
    let result = execute_named(
        &game_state_with(LifecycleState::Unreachable),
        "tool_help",
        json!({"name": "list_work_orders"}),
    )
    .await;
    let result = serde_json::from_str::<Value>(&result).unwrap();

    assert_eq!(result["tool"], "list_work_orders");
    assert!(result["help"]
        .as_str()
        .unwrap()
        .contains("resident's current job/status"));
}

#[tokio::test]
async fn tool_help_should_reject_unknown_tools() {
    let result = execute_named(&game_state(), "tool_help", json!({"name": "unknown"})).await;

    assert!(serde_json::from_str::<Value>(&result).unwrap()["error"]
        .as_str()
        .unwrap()
        .contains("Unknown tool"));
}

#[test]
fn tool_names_are_unique() {
    let mut names = registry().iter().map(|s| s.name).collect::<Vec<_>>();
    names.sort_unstable();
    names.dedup();
    assert_eq!(names.len(), registry().len());
}

#[tokio::test]
async fn bad_arguments_are_rejected_before_touching_the_game() {
    let cases = [
        ("list_residents", json!({"offset": 5001})),
        ("list_residents", json!({"offset": u64::MAX})),
        ("list_pets_livestock", json!({"limit": 0})),
        ("list_other_creatures", json!({"limit": 51})),
        ("list_dead_missing", json!({"offset": -1})),
        ("list_residents", json!({"query": "dwarf"})),
        ("get_unit_details", json!({})),
        ("get_unit_details", json!({"unit_ids": []})),
        (
            "get_unit_details",
            json!({"unit_ids": [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11]}),
        ),
        (
            "get_unit_details",
            json!({"unit_ids": [1], "include": ["unknown"]}),
        ),
        ("list_work_details", json!({"offset": 5001})),
        ("list_work_details", json!({"unit_id": -1})),
        ("list_work_details", json!({"unrecognized": true})),
        ("list_work_details", json!({"labor": 5})),
        ("get_labor_coverage", json!({})),
        ("get_labor_coverage", json!({"labor": ""})),
        (
            "get_labor_coverage",
            json!({"labor": "mine", "idle_only": "yes"}),
        ),
        ("list_work_orders", json!({"offset": 5001})),
        ("list_work_orders", json!({"limit": 0})),
        ("list_work_orders", json!({"search": 1})),
        ("list_work_orders", json!({"unrecognized": true})),
        ("list_work_orders", json!({"detail": "brief"})),
        ("list_work_orders", json!({"id": -1})),
        ("list_stockpiles", json!({"detail": 1})),
        ("list_stockpiles", json!({"id": i64::MAX})),
        ("list_zones", json!({"id": -1})),
        ("list_zones", json!({"z": 1.5})),
        ("get_reaction", json!({})),
        (
            "get_reaction",
            json!({"code": "PIG_IRON_MAKING", "search": "pig iron"}),
        ),
        ("get_reaction", json!({"search": "iron", "limit": 0})),
        (
            "get_reaction",
            json!({"code": "iron", "unrecognized": true}),
        ),
        ("get_floor_plan", json!({})),
        ("get_floor_plan", json!({"z": 0, "width": 97})),
        ("get_floor_plan", json!({"z": 0, "height": 0})),
        ("get_floor_plan", json!({"z": 0, "x": -1})),
        ("inspect_tile", json!({"x": 1, "y": 1})),
        ("inspect_tile", json!({"x": -1, "y": 1, "z": 1})),
        (
            "inspect_tile",
            json!({"x": 1, "y": 1, "z": 1, "unknown": true}),
        ),
        ("find_candidates", json!({"limit": 26})),
        ("find_candidates", json!({"skill_class": "combat"})),
        ("find_candidates", json!({"sort_by": "skill"})),
        ("find_candidates", json!({"coverage_skill_key": "mining"})),
        (
            "find_candidates",
            json!({"coverage_labor": "mining", "coverage_min_skill_level": 1}),
        ),
        (
            "find_candidates",
            json!({"coverage_labor": "mining", "coverage_skill_key": "mining", "coverage_min_skill_level": -1}),
        ),
        ("find_candidates", json!({"skill_key": " "})),
        ("find_candidates", json!({"unknown": true})),
        ("get_fortress_overview", json!({"x": 1})),
        ("get_next_urgent_announcements", json!({"limit": 0})),
        (
            "get_next_mundane_announcements",
            json!({"from": "not a date"}),
        ),
        ("get_recent_announcements", json!({"from": "not a date"})),
        ("diagnose_production_block", json!({})),
    ];
    for state in [LifecycleState::Unreachable, LifecycleState::MapLoaded] {
        let game = game_state_with(state);
        for (name, args) in &cases {
            let result = execute_classified(&game, name, args.clone()).await;
            assert_eq!(
                result.error_category,
                Some(ToolFailureCategory::InvalidArguments),
                "{state:?} {name} {args}: {}",
                result.text
            );
        }
    }
}

#[tokio::test]
async fn should_preserve_fortress_gate_for_valid_boundary_arguments() {
    let game = game_state_with(LifecycleState::Unreachable);
    for (name, args) in [
        ("list_residents", json!({"offset": 5000, "limit": 1})),
        ("get_next_urgent_announcements", json!({})),
        (
            "get_recent_announcements",
            json!({"category": "", "from": null}),
        ),
        (
            "get_unit_details",
            json!({"unit_ids": [1], "include": ["skills"]}),
        ),
    ] {
        let result = execute_classified(&game, name, args.clone()).await;
        assert_eq!(
            result.error_category,
            Some(ToolFailureCategory::FortressUnavailable),
            "{name} {args}: {}",
            result.text
        );
    }
}

#[test]
fn should_sort_tool_list_and_explain_call_syntax() {
    let list = describe_tools();
    let (tools, instructions) = list.split_once("\n\n").unwrap();
    let names: Vec<_> = tools
        .lines()
        .skip(1)
        .map(|line| line.split('(').next().unwrap())
        .collect();
    assert!(names.windows(2).all(|pair| pair[0] < pair[1]));
    assert!(names.contains(&"tool_help"));
    assert!(instructions.contains("/call <tool>"));
    assert!(instructions.contains("key=value"));
    assert!(instructions.contains("{\"key\": \"value\"}"));
}

#[test]
fn tool_descriptions_list_arguments() {
    let list = describe_tools();
    for spec in registry() {
        assert!(list.contains(spec.name));
    }
    assert!(
        list.contains("get_unit_details(unit_ids, [include], [skill_class], [min_skill_level])")
    );
    assert!(list.contains("list_residents([offset], [limit], [search])"));
    assert!(list.contains("get_fortress_overview()"));
    assert!(list.contains("get_fortress_geometry()"));
    assert!(list.contains("get_floor_plan(z, [x], [y], [width], [height])"));
    assert!(list.contains("list_work_details"));
    assert!(list.contains("get_labor_coverage(labor, [idle_only], [offset], [limit])"));
    assert!(list.contains("list_work_orders"));

    let text = describe_tool("get_unit_details").unwrap();
    assert!(text.contains("unit_ids (array, required)"));
    assert!(text.contains("attributes"));
    assert!(text.contains("inventory"));
    assert!(text.contains("work"));
    assert!(text.contains("specialized"));
    assert!(text.contains("native labor toggles"));
    assert!(text.contains("historical provenance"));
    let text = describe_tool("list_work_details").unwrap();
    assert!(text.contains("search"));
    assert!(text.contains("labor"));
    assert!(text.contains("unit_id"));
    assert!(text.contains("assignment_mode"));
    assert!(text.contains("selected_workers"));
    assert!(text.contains("specialized"));
    assert!(describe_tool("list_stockpiles")
        .unwrap()
        .contains("links-only mode"));
    assert!(describe_tool("list_workshops")
        .unwrap()
        .contains("stockpile/workshop links"));
    assert!(describe_tool("list_workshops")
        .unwrap()
        .contains("wait_reasons"));
    assert!(describe_tool("diagnose_production_block")
        .unwrap()
        .contains("workshop_id"));
    let text = describe_tool("get_labor_coverage").unwrap();
    assert!(text.contains("labor (string, required)"));
    assert!(text.contains("idle_only"));
    let text = describe_tool("list_work_orders").unwrap();
    assert!(text.contains("search"));
    assert!(text.contains("offset"));
    assert!(text.contains("limit"));
    let description = &registry()
        .iter()
        .find(|spec| spec.name == "list_work_orders")
        .unwrap()
        .description;
    assert!(description
        .contains("Prefer this to determine whether production has already been ordered"));
    assert!(description.contains("list_workshops"));
    assert!(description.contains("resident's current job/status"));
    assert!(description.contains("labor/work-detail assignments"));
    let text = describe_tool("list_residents").unwrap();
    assert!(text.contains("limit (integer, optional) [1..50]"));
    assert!(describe_tool("get_fortress_overview")
        .unwrap()
        .contains("Arguments: none"));
    assert!(describe_tool("get_next_urgent_announcements")
        .unwrap()
        .contains("Arguments: none"));
    assert!(describe_tool("get_next_mundane_announcements")
        .unwrap()
        .contains("Arguments: none"));
    assert!(describe_tool("get_recent_announcements")
        .unwrap()
        .contains("before_id"));
    assert!(describe_tool("get_urgent_announcements").is_err());
    let text = describe_tool("get_floor_plan").unwrap();
    assert!(text.contains("z (integer, required)"));
    assert!(text.contains("hidden and unavailable tiles are '?'"));
    assert!(text.contains("floor, not vacant space"));
    let text = describe_tool("inspect_tile").unwrap();
    assert!(text.contains("x (integer, required)"));
    assert!(text.contains("Hidden tiles return only a redaction note"));
    assert!(describe_tool("nope").is_err());
}

#[test]
fn should_preserve_occupancy_guidance_when_floor_plan_descriptions_are_shortened() {
    let spec = registry()
        .iter()
        .find(|spec| spec.name == "get_floor_plan")
        .unwrap();
    let short = spec.short_description();

    for guidance in [
        "terrain-only",
        "separate places",
        "workshops",
        "zones",
        "stockpiles",
    ] {
        assert!(short.contains(guidance), "{short}");
    }
}

#[test]
fn short_descriptions_should_reduce_initial_tool_context() {
    let detailed_description_tokens = registry()
        .iter()
        .map(|spec| tokenx_rs::estimate_token_count(spec.description))
        .sum::<usize>();
    let exposed_description_tokens = definitions()
        .iter()
        .filter_map(|definition| definition.description.as_deref())
        .map(tokenx_rs::estimate_token_count)
        .sum::<usize>();

    assert!(exposed_description_tokens < detailed_description_tokens / 2);
}

#[test]
fn get_unit_details_schema_advertises_inventory() {
    let spec = registry()
        .iter()
        .find(|spec| spec.name == "get_unit_details")
        .unwrap();
    let include_parts = spec.schema["properties"]["include"]["items"]["enum"]
        .as_array()
        .unwrap();
    assert!(include_parts.contains(&json!("inventory")));
}

#[test]
fn get_unit_details_schema_advertises_work() {
    let spec = registry()
        .iter()
        .find(|spec| spec.name == "get_unit_details")
        .unwrap();
    let include_parts = spec.schema["properties"]["include"]["items"]["enum"]
        .as_array()
        .unwrap();
    assert!(include_parts.contains(&json!("work")));
}

#[test]
fn get_unit_details_schema_advertises_relations() {
    let spec = registry()
        .iter()
        .find(|spec| spec.name == "get_unit_details")
        .unwrap();
    let include_parts = spec.schema["properties"]["include"]["items"]["enum"]
        .as_array()
        .unwrap();
    assert!(include_parts.contains(&json!("relations")));
}

#[test]
fn list_work_details_schema_is_strict_and_has_expected_arguments() {
    let spec = registry()
        .iter()
        .find(|spec| spec.name == "list_work_details")
        .unwrap();
    assert_eq!(spec.schema["additionalProperties"], false);
    assert_eq!(spec.schema["properties"]["unit_id"]["minimum"], 0);
    assert!(spec.schema["properties"].get("search").is_some());
    assert!(spec.schema["properties"].get("labor").is_some());
    assert!(spec.schema["properties"].get("offset").is_some());
    assert!(spec.schema["properties"].get("limit").is_some());
}

#[test]
fn list_work_orders_schema_is_strict_and_has_expected_arguments() {
    let spec = registry()
        .iter()
        .find(|spec| spec.name == "list_work_orders")
        .unwrap();
    assert_eq!(spec.schema["additionalProperties"], false);
    assert_eq!(
        spec.schema["properties"]["offset"]["maximum"],
        MAX_WORK_ORDER_OFFSET
    );
    assert_eq!(spec.schema["properties"]["limit"]["minimum"], 1);
    assert_eq!(
        spec.schema["properties"]["limit"]["maximum"],
        MAX_ITEM_PAGE_SIZE
    );
    assert!(spec.schema["properties"].get("search").is_some());

    let args: ListWorkOrdersArgs = parse_args(json!({})).unwrap();
    assert_eq!(
        args,
        ListWorkOrdersArgs {
            search: None,
            id: None,
            detail: ListDetail::Summary,
            offset: 0,
            limit: DEFAULT_COMPACT_LIST_LIMIT,
        }
    );
}

#[test]
fn should_default_to_summary_pages_when_stockpile_and_zone_arguments_are_empty() {
    let stockpiles: ListStockpilesArgs = parse_args(json!({})).unwrap();
    let zones: ListZonesArgs = parse_args(json!({})).unwrap();
    assert_eq!(
        stockpiles,
        ListStockpilesArgs {
            category: None,
            name: None,
            id: None,
            detail: ListDetail::Summary,
            offset: 0,
            limit: 10,
        }
    );
    assert_eq!(
        zones,
        ListZonesArgs {
            zone_type: None,
            id: None,
            z: None,
            detail: ListDetail::Summary,
            offset: 0,
            limit: 10,
        }
    );
}

#[test]
fn should_parse_targeted_full_detail_when_combined_with_existing_zone_filters() {
    let args: ListZonesArgs = parse_args(json!({
        "type": "meeting", "id": 123, "z": -5, "detail": "full", "limit": 50,
    }))
    .unwrap();
    assert_eq!(
        args,
        ListZonesArgs {
            zone_type: Some("meeting".to_owned()),
            id: Some(123),
            z: Some(-5),
            detail: ListDetail::Full,
            offset: 0,
            limit: 50,
        }
    );
}

#[test]
fn get_reaction_schema_is_strict_and_defaults_to_available_reactions() {
    let spec = registry()
        .iter()
        .find(|spec| spec.name == "get_reaction")
        .unwrap();
    assert_eq!(spec.schema["additionalProperties"], false);
    assert_eq!(
        spec.schema["properties"]["offset"]["maximum"],
        MAX_REACTION_OFFSET
    );
    assert_eq!(spec.schema["properties"]["limit"]["minimum"], 1);
    assert_eq!(
        spec.schema["properties"]["limit"]["maximum"],
        MAX_ITEM_PAGE_SIZE
    );
    assert!(spec.schema["properties"].get("code").is_some());
    assert!(spec.schema["properties"].get("search").is_some());

    let args: GetReactionArgs = parse_args(json!({})).unwrap();
    assert_eq!(
        args,
        GetReactionArgs {
            code: None,
            search: None,
            available_only: true,
            offset: 0,
            limit: DEFAULT_REACTION_LIMIT,
        }
    );
}

#[test]
fn list_creatures_defaults() {
    let args: ListCreaturesArgs = parse_args(Value::Null).unwrap();
    assert_eq!(
        args,
        ListCreaturesArgs {
            offset: 0,
            limit: 25,
            search: None
        }
    );
}

#[test]
fn budget_is_capped_per_turn() {
    let mut budget = ToolBudget::new();
    for _ in 0..MAX_TOOL_CALLS_PER_TURN {
        assert!(budget.take("get_fortress_overview").is_ok());
    }
    assert!(budget.take("get_fortress_overview").is_err());
}

#[test]
fn budget_does_not_charge_format_game_time() {
    let mut budget = ToolBudget::new();
    for _ in 0..MAX_TOOL_CALLS_PER_TURN + 5 {
        assert!(budget.take("format_game_time").is_ok());
    }
    assert!(!budget.exhausted());
}

#[tokio::test]
async fn format_game_time_returns_a_clock_only_when_asked() {
    // The tool answers from its arguments, so no fortress is needed.
    let game = game_state_with(LifecycleState::Unreachable);
    let time = json!({"game_time": "00250-01-05F14:00:00"});

    let full = execute_named(&game, "format_game_time", time.clone()).await;
    let full: Value = serde_json::from_str(&full).unwrap();
    assert_eq!(
        full["friendly"],
        "5th Granite, Early Spring, Year 250 14:00:00"
    );
    assert_eq!(full["game_time"], "00250-01-05F14:00:00");

    let mut date_only = time.clone();
    date_only["detail"] = json!("date");
    let date = execute_named(&game, "format_game_time", date_only).await;
    let date: Value = serde_json::from_str(&date).unwrap();
    assert_eq!(date["friendly"], "5th Granite, Early Spring, Year 250");
    // The canonical sortable time is returned either way, so the assistant can
    // quote or re-format it without another call.
    assert_eq!(date["game_time"], "00250-01-05F14:00:00");

    // An unadvertised detail level is refused rather than silently ignored.
    let mut unknown = time;
    unknown["detail"] = json!("clock");
    let error = execute_named(&game, "format_game_time", unknown).await;
    let error: Value = serde_json::from_str(&error).unwrap();
    assert_eq!(error["error"], "detail must be one of [\"full\",\"date\"].");
}
