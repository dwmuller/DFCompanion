use crate::notifications::NotificationHistory;

use super::*;

#[test]
fn should_reject_all_fortress_writes_before_connecting_in_read_only_mode() {
    let history = NotificationHistory::new();
    let lifecycle = watch::channel(LifecycleStatus::default()).1;
    let game = GameState::new_with_mode(Notifier::new(history), lifecycle, true);
    assert!(game
        .save_fortress_settings("session", "", false, false)
        .is_err());
    assert!(game.set_checkin_event_turns("session", true).is_err());
    assert!(game.set_checkin_interval("session", Some(1200)).is_err());
    assert!(game
        .advance_checkin("session", 1, 1200, None, 2400)
        .is_err());
    assert!(game.save_settings("session", None).is_err());
    assert!(game.save_chat_state("session", "{}").is_err());
    assert!(game.pause_for_ai_block("blocked").is_err());
}

#[test]
fn should_accept_an_empty_signal_page_after_the_cursor() {
    let signals: PolledSignals = serde_json::from_value(serde_json::json!({
        "ids": [], "has_more": false, "retention_gap": false,
        "game_tick": 100800000, "game_date": "250-01-01:0", "paused": true,
        "checkin": {"revision": 0}
    }))
    .unwrap();
    assert!(signals.validate(Some(42)).is_ok());
}

#[test]
fn should_reject_signal_pages_that_repeat_an_announcement() {
    let signals: PolledSignals = serde_json::from_value(serde_json::json!({
        "ids": [42], "last_scanned_id": 42, "has_more": false,
        "retention_gap": false, "game_tick": 100800000,
        "game_date": "250-01-01:0", "paused": false,
        "checkin": {"revision": 0}
    }))
    .unwrap();
    assert!(signals.validate(Some(42)).is_err());
}

#[test]
fn should_reject_checkin_with_a_pending_tick_but_no_date() {
    let signals: PolledSignals = serde_json::from_value(serde_json::json!({
        "ids": [], "has_more": false, "retention_gap": false,
        "game_tick": 100800000, "game_date": "250-01-01:0", "paused": false,
        "checkin": {"revision": 1, "interval": 1200, "next_due": 100801200,
                    "pending_tick": 100800000}
    }))
    .unwrap();
    assert!(signals.validate(None).is_err());
}

#[test]
fn should_convert_game_dates_to_year_relative_ticks() {
    assert_eq!(game_date_to_tick("250-01-01:600"), Some(100_800_600));
    assert_eq!(game_date_to_tick("250-02-01"), Some(100_800_000 + 33_600));
    assert_eq!(game_date_to_tick("250-12-28:1199"), Some(251 * 403_200 - 1));
    // The sortable form names the same instant as the date-only form.
    assert_eq!(
        game_date_to_tick("00250-02-01F00:00:00"),
        Some(100_800_000 + 33_600)
    );
    assert_eq!(game_date_to_tick("invalid"), None);
}

#[test]
fn should_round_trip_chat_state_when_compressed_for_rpc() {
    let state = "{\"message\":\"Dwarves: \u{00e5}, \u{2603}, \\u0000\"}".repeat(64);
    let encoded = encode_chat_state(&state).unwrap();
    assert!(encoded.len() < state.len());
    assert_eq!(
        decode_chat_state(&format!("zstd:{encoded}")).unwrap(),
        Some(state)
    );
}

#[test]
fn should_restore_legacy_chat_state_without_compression() {
    let state = r#"{"version":1,"messages":[]}"#;
    assert_eq!(
        decode_chat_state(&format!("json:{state}")).unwrap(),
        Some(state.to_owned())
    );
}

#[test]
fn should_round_trip_large_append_only_history_through_snapshot_codec() {
    use crate::notes::{NoteWorkspace, Notes, FORT_HISTORY_ID, MAX_APPEND_ONLY_NOTE_TEXT_BYTES};
    use std::sync::{atomic::AtomicU64, Arc};
    let initial = Notes::with_fort_history();
    let mut workspace = NoteWorkspace::new(initial.clone(), Arc::new(AtomicU64::new(1)));
    workspace
        .append(
            FORT_HISTORY_ID,
            "\0".repeat(MAX_APPEND_ONLY_NOTE_TEXT_BYTES),
        )
        .unwrap();
    for _ in 0..2 {
        workspace.create("\0".repeat(15_000)).unwrap();
    }
    let state = crate::ai::PersistedChatState {
        history: crate::ai::History::with_test_summary(
            &"\0".repeat(30_000),
            &crate::ai::History::default(),
        ),
        notes: workspace.commit(&initial).unwrap(),
        next_note_id: 3,
        knowledge_versions: None,
        newest_processed_urgent_announcement_id: None,
        newest_processed_mundane_announcement_id: None,
        last_prompt_game_tick: None,
    };
    let json = state.to_snapshot_json("250-01-01:0").unwrap();
    assert!(json.len() > 1024 * 1024);
    let encoded = encode_chat_state(&json).unwrap();
    let decoded = decode_chat_state(&format!("zstd:{encoded}"))
        .unwrap()
        .unwrap();
    assert_eq!(
        crate::ai::PersistedChatState::from_snapshot_json(&decoded)
            .unwrap()
            .0,
        state
    );
    let split = split_chat_state(&json).unwrap();
    let reply = format!(
        "split:{}",
        serde_json::json!({
            "game_date": split.game_date,
            "chat_history": encode_chat_state(&split.history).unwrap(),
            "chat_notes": encode_chat_state(&split.notes).unwrap(),
            "knowledge_versions": split.knowledge_versions
        })
    );
    let decoded = decode_chat_state(&reply).unwrap().unwrap();
    assert_eq!(
        crate::ai::PersistedChatState::from_snapshot_json(&decoded)
            .unwrap()
            .0,
        state
    );
}

#[test]
fn should_record_the_real_world_save_time_in_chat_snapshots() {
    let state = r#"{"version":2,"game_date":"255-02-12:610","summary":"s","messages":[]}"#;
    let saved_at = chrono::DateTime::parse_from_rfc3339("2026-12-30T21:14:05Z")
        .unwrap()
        .with_timezone(&chrono::Utc);

    let stamped = stamp_chat_save_time(state, saved_at).unwrap();

    let snapshot: serde_json::Value = serde_json::from_str(&stamped).unwrap();
    assert_eq!(snapshot["saved_at"], "2026-12-30T21:14:05Z");
}

#[test]
fn should_round_trip_chat_state_when_split_into_history_and_notes() {
    let state = r#"{"version":2,"game_date":"255-02-12:610","summary":"s","messages":[],"notes":[],"next_note_id":3}"#;
    let split = split_chat_state(state).unwrap();
    assert!(!split.history.contains("notes"));
    assert!(split.notes.contains("next_note_id"));
    let merged = merge_chat_state(
        &split.game_date,
        Some(&split.history),
        Some(&split.notes),
        None,
        None,
        None,
    )
    .unwrap();
    let expected: serde_json::Value = serde_json::from_str(state).unwrap();
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&merged).unwrap(),
        expected
    );
}

#[test]
fn should_preserve_knowledge_baseline_when_one_chat_part_is_cleared() {
    let versions = crate::knowledge::versions(&[crate::knowledge::Article {
        id: "reference".into(),
        title: "Reference".into(),
        sources: vec![],
        keywords: vec![],
        text: "Content".into(),
    }]);
    let state = crate::ai::PersistedChatState {
        knowledge_versions: Some(versions.clone()),
        ..Default::default()
    }
    .to_snapshot_json("250-01-01:0")
    .unwrap();
    let split = split_chat_state(&state).unwrap();
    assert!(!split.history.contains("knowledge_versions"));
    assert!(!split.notes.contains("knowledge_versions"));
    for (history, notes) in [
        (Some(split.history.as_str()), None),
        (None, Some(split.notes.as_str())),
        (None, None),
    ] {
        let merged = merge_chat_state(
            &split.game_date,
            history,
            notes,
            split.knowledge_versions.as_deref(),
            split.newest_processed_urgent_announcement_id,
            split.newest_processed_mundane_announcement_id,
        )
        .unwrap();
        assert_eq!(
            crate::ai::PersistedChatState::from_snapshot_json(&merged)
                .unwrap()
                .0
                .knowledge_versions,
            Some(versions.clone())
        );
    }
}

#[test]
fn should_reject_a_knowledge_baseline_in_the_saved_history_part() {
    let history = r#"{"version":2,"game_date":"250-01-01:0","summary":"","messages":[],"knowledge_versions":{}}"#;
    assert_eq!(
        merge_chat_state(
            "250-01-01:0",
            Some(history),
            None,
            Some(r#"{"reference":{"fingerprint":"different"}}"#),
            None,
            None,
        )
        .unwrap_err(),
        "Saved chat history contains a misplaced knowledge baseline."
    );
}

#[test]
fn should_restore_knowledge_only_when_both_chat_parts_are_cleared() {
    let reply = r#"split:{"game_date":"250-01-01:0","knowledge_versions":"{}"}"#;
    let state = decode_chat_state(reply).unwrap().unwrap();
    let (state, _) = crate::ai::PersistedChatState::from_snapshot_json(&state).unwrap();
    assert_eq!(state.knowledge_versions, Some(Default::default()));
}

#[test]
fn should_round_trip_a_separate_knowledge_baseline_through_the_split_reply() {
    let versions = crate::knowledge::versions(&[crate::knowledge::Article {
        id: "reference".into(),
        title: "Reference".into(),
        sources: vec![],
        keywords: vec![],
        text: "Content".into(),
    }]);
    let state = crate::ai::PersistedChatState {
        knowledge_versions: Some(versions),
        ..Default::default()
    };
    let split = split_chat_state(&state.to_snapshot_json("250-01-01:0").unwrap()).unwrap();
    let reply = format!(
        "split:{}",
        serde_json::json!({
            "game_date": split.game_date,
            "chat_history": encode_chat_state(&split.history).unwrap(),
            "chat_notes": encode_chat_state(&split.notes).unwrap(),
            "knowledge_versions": split.knowledge_versions,
        })
    );
    let restored = decode_chat_state(&reply).unwrap().unwrap();
    assert_eq!(
        crate::ai::PersistedChatState::from_snapshot_json(&restored)
            .unwrap()
            .0,
        state
    );
}

#[test]
fn should_reject_a_malformed_separate_knowledge_baseline() {
    for versions in ["[1]", "{"] {
        assert!(merge_chat_state("250-01-01:0", None, None, Some(versions), None, None).is_err());
    }
}

#[test]
fn should_restore_empty_history_when_only_notes_are_saved() {
    let notes = r#"{"notes":[],"next_note_id":4}"#;
    let merged: serde_json::Value = serde_json::from_str(
        &merge_chat_state("255-02-12:610", None, Some(notes), None, None, None).unwrap(),
    )
    .unwrap();
    assert_eq!(merged["messages"], serde_json::json!([]));
    assert_eq!(merged["game_date"], "255-02-12:610");
    assert_eq!(merged["next_note_id"], 4);
}

#[test]
fn should_report_no_chat_state_when_split_reply_has_no_parts() {
    assert_eq!(
        decode_chat_state(r#"split:{"game_date":"255-02-12:610"}"#).unwrap(),
        None
    );
}

#[test]
fn should_report_no_chat_state_when_reply_is_empty() {
    assert_eq!(decode_chat_state("").unwrap(), None);
}

#[test]
fn should_reject_corrupt_or_unrecognized_chat_state_encoding() {
    for reply in ["unknown:data", "zstd:!!!!", "zstd:YWJj"] {
        assert!(decode_chat_state(reply).is_err(), "{reply}");
    }
}

#[test]
fn should_reject_chat_state_when_decompressed_data_is_not_utf8() {
    let encoded = BASE64.encode(zstd::stream::encode_all(&[0xff][..], 0).unwrap());
    assert!(decode_chat_state(&format!("zstd:{encoded}"))
        .unwrap_err()
        .contains("not UTF-8"));
}

#[test]
fn should_reject_chat_state_when_decompressed_size_exceeds_limit() {
    let state = "a".repeat(crate::ai::MAX_SNAPSHOT_BYTES + 1);
    let encoded = BASE64.encode(zstd::stream::encode_all(state.as_bytes(), 0).unwrap());
    assert!(decode_chat_state(&format!("zstd:{encoded}"))
        .unwrap_err()
        .contains("size limit"));
}

#[test]
fn game_dates_are_validated() {
    for ok in [
        "254-07-05",
        "254-7-5:0",
        "1-12-28:1199",
        "00254-07-05F14:00:00",
        "254-07-05F00:00",
        "254-01-01 12:00:00",
    ] {
        assert!(validate_game_date(ok).is_ok(), "{ok}");
    }
    for bad in [
        "",
        "254-13-01",
        "254-01-29",
        "254-01",
        "254-01-01:1200",
        "254-01-01:x",
        "a-b-c",
        "-1-01-01",
        "00254-07-05F14:05:00",
    ] {
        assert!(validate_game_date(bad).is_err(), "{bad}");
    }
}

#[test]
fn should_read_calendar_fields_from_a_legacy_game_date() {
    let timestamp = "254-12-28:1199"
        .parse::<crate::df_time::Timestamp>()
        .unwrap();
    assert_eq!(timestamp.year(), 254);
    assert_eq!(timestamp.month(), 12);
    assert_eq!(timestamp.day(), 28);
    assert_eq!(timestamp.tick_in_day(), 1199);
    assert_eq!(
        game_date_to_tick("254-12-28:1199"),
        Some(u64::try_from(timestamp.absolute_ticks()).unwrap())
    );
    assert!("255-01-01:1200"
        .parse::<crate::df_time::Timestamp>()
        .is_err());
}

#[test]
fn should_parse_lifecycle_snapshot_when_fortress_site_is_loaded() {
    let snapshot: LifecycleSnapshot = serde_json::from_value(json!({
        "world_loaded": true,
        "map_loaded": true,
        "fortress_name": "Bridgedmine",
        "session_id": "a",
        "fortress_persona_id": "persona-1"
    }))
    .unwrap();

    assert_eq!(snapshot.session_id.as_deref(), Some("a"));
    assert_eq!(snapshot.fortress_persona_id.as_deref(), Some("persona-1"));
}

#[test]
fn should_reject_a_persona_id_when_no_fortress_is_loaded() {
    let snapshot: LifecycleSnapshot = serde_json::from_value(json!({
        "world_loaded": true,
        "map_loaded": false,
        "fortress_name": "",
        "fortress_persona_id": "persona-1"
    }))
    .unwrap();

    assert!(snapshot.validate().is_err());
}

#[test]
fn should_reject_a_malformed_persona_id_when_a_fortress_is_loaded() {
    let snapshot: LifecycleSnapshot = serde_json::from_value(json!({
        "world_loaded": true,
        "map_loaded": true,
        "fortress_name": "Bridgedmine",
        "session_id": "a",
        "fortress_persona_id": "invalid\npersona"
    }))
    .unwrap();

    assert!(snapshot.validate().is_err());
}

#[test]
fn should_parse_lifecycle_snapshot_when_no_fortress_site_is_loaded() {
    let snapshot: LifecycleSnapshot = serde_json::from_value(json!({
        "world_loaded": true,
        "map_loaded": false,
        "fortress_name": ""
    }))
    .unwrap();

    assert_eq!(snapshot.session_id, None);
}

#[test]
fn should_reject_loaded_lifecycle_when_session_is_missing() {
    let snapshot = LifecycleSnapshot {
        checkin: None,
        world_loaded: true,
        map_loaded: true,
        fortress_name: "Bridgedmine".to_owned(),
        session_id: None,
        fortress_persona_id: None,
    };
    assert!(snapshot.validate().is_err());
}

#[test]
fn empty_detail_lists_are_restored() {
    let mut details = json!({
        "skills": {},
        "mind": {"recent_thoughts": {}, "unmet_needs": [1]},
        "inventory": {"items": {}},
        "relations": {"affiliations": {}, "worshipped_deities": {}},
        "work": {"work_details": {}}
    });
    restore_empty_lists(&mut details);
    assert_eq!(details["skills"], json!([]));
    assert_eq!(details["mind"]["recent_thoughts"], json!([]));
    assert_eq!(details["mind"]["unmet_needs"], json!([1]));
    assert_eq!(details["inventory"]["items"], json!([]));
    assert_eq!(details["relations"]["affiliations"], json!([]));
    assert_eq!(details["relations"]["worshipped_deities"], json!([]));
    assert_eq!(details["work"]["work_details"], json!([]));
    let mut plain = json!({"id": 1});
    restore_empty_lists(&mut plain);
    assert_eq!(plain, json!({"id": 1}));
}

#[test]
fn should_preserve_relation_error_when_data_is_unavailable() {
    let mut details = json!({
        "relations": {"error": "This unit has no historical figure data."}
    });

    restore_empty_lists(&mut details);

    assert_eq!(
        details["relations"],
        json!({"error": "This unit has no historical figure data."})
    );
}

#[test]
fn inventory_is_a_supported_detail_part_and_unknown_parts_are_rejected() {
    assert!(validate_detail_parts(&["inventory".to_owned()]).is_ok());
    let error = validate_detail_parts(&["unknown".to_owned()]).unwrap_err();
    assert!(error.contains("Unknown part \"unknown\""));
}

#[test]
fn work_is_a_supported_detail_part_and_unknown_parts_are_rejected() {
    assert!(validate_detail_parts(&["work".to_owned()]).is_ok());
    let error = validate_detail_parts(&["unknown".to_owned()]).unwrap_err();
    assert!(error.contains("Unknown part \"unknown\""));
}

#[test]
fn relations_is_a_supported_detail_part_and_unknown_parts_are_rejected() {
    assert!(validate_detail_parts(&["relations".to_owned()]).is_ok());
    let error = validate_detail_parts(&["unknown".to_owned()]).unwrap_err();
    assert!(error.contains("Unknown part \"unknown\""));
}

#[test]
fn empty_labor_relationship_lists_are_restored() {
    let mut details = json!({
        "work": {
            "enabled_labors": [
                {"name": "mine", "details": {}}
            ],
            "active_automation": {}
        }
    });

    restore_empty_lists(&mut details);

    assert_eq!(details["work"]["active_automation"], json!([]));
    assert_eq!(details["work"]["enabled_labors"][0]["details"], json!([]));
}

#[test]
fn labor_coverage_normalizes_empty_relationship_lists() {
    let mut result = json!({
        "covering_details": {},
        "residents": [
            {"id": 1, "applicable_details": {}}
        ]
    });
    restore_empty_list(&mut result["covering_details"]);
    restore_empty_list(&mut result["residents"]);
    for resident in result["residents"].as_array_mut().unwrap() {
        restore_empty_list(&mut resident["applicable_details"]);
    }

    assert_eq!(result["covering_details"], json!([]));
    assert_eq!(result["residents"][0]["applicable_details"], json!([]));
}

#[test]
fn empty_work_detail_lists_are_restored() {
    let mut result = json!({"work_details": {}, "notes": "unchanged"});
    restore_work_detail_lists(&mut result);
    assert_eq!(result["work_details"], json!([]));
    assert_eq!(result["notes"], "unchanged");

    let mut details = json!({
        "work": {
            "work_details": [
                {"labors": {}, "explicit_member": false},
                {"labors": ["mining"]}
            ]
        }
    });
    restore_empty_lists(&mut details);
    assert_eq!(details["work"]["work_details"][0]["labors"], json!([]));
    assert_eq!(
        details["work"]["work_details"][1]["labors"],
        json!(["mining"])
    );
}

#[test]
fn empty_work_order_lists_are_restored() {
    let mut result = json!({
        "work_orders": [
            {
                "item_conditions": [{"contains": {}}],
                "order_conditions": {}
            },
            {"item_conditions": [{"comparison": "at_least"}], "order_conditions": []}
        ]
    });
    restore_work_order_lists(&mut result);
    assert_eq!(
        result["work_orders"][0]["item_conditions"][0]["contains"],
        json!([])
    );
    assert_eq!(result["work_orders"][0]["order_conditions"], json!([]));
    assert_eq!(
        result["work_orders"][1]["item_conditions"],
        json!([{"comparison": "at_least"}])
    );
    assert_eq!(result["work_orders"][1]["order_conditions"], json!([]));

    let mut empty = json!({"work_orders": {}});
    restore_work_order_lists(&mut empty);
    assert_eq!(empty["work_orders"], json!([]));
}

#[test]
fn should_preserve_omitted_conditions_when_restoring_compact_work_orders() {
    let mut result = json!({
        "detail": "summary", "omitted_fields": ["item_conditions", "order_conditions"],
        "work_orders": [{"id": 1, "item_condition_count": 2, "order_condition_count": 0}]
    });
    let original = result.clone();
    restore_work_order_lists(&mut result);
    assert_eq!(result, original);
}

#[test]
fn should_preserve_omitted_links_when_restoring_compact_stockpiles() {
    let mut result = json!({
        "detail": "summary", "omitted_fields": ["stockpile_links", "subfilters"],
        "stockpiles": [{"id": 1, "link_counts": {"give_to_workshops": 0}}]
    });
    let original = result.clone();
    restore_stockpile_lists(&mut result);
    assert_eq!(result, original);
}

#[test]
fn should_restore_empty_coverage_when_full_detail_has_no_mode_omissions() {
    let mut result = json!({"work_orders": {}, "detail": "full", "omitted_fields": {}});
    restore_work_order_lists(&mut result);
    assert_eq!(
        result,
        json!({"work_orders": [], "detail": "full", "omitted_fields": []})
    );
}

#[test]
#[ignore = "requires DFHack to execute isolated Lua fixtures"]
fn should_reduce_tool_visible_payloads_when_lua_list_details_are_compact() {
    let root = serde_json::to_string(env!("CARGO_MANIFEST_DIR")).unwrap();
    let script = format!(
        r#"
        local root = {root}
        local fixture = assert(loadfile(root .. '\\tests\\list_tool_responses.lua'))
        print(require('json').encode(fixture(root)))
    "#
    );
    let response = dfhack_remote::connect()
        .expect("DFHack must be running for isolated Lua fixtures")
        .core()
        .run_command(dfhack_remote::CoreRunCommandRequest {
            command: "lua".to_owned(),
            arguments: vec![script],
        })
        .expect("Could not execute isolated Lua list fixtures");
    let output: String = response
        .fragments
        .iter()
        .map(|part| part.text.as_str())
        .collect();
    let fixtures: Value = serde_json::from_str(output.trim()).expect("Invalid Lua fixture output");
    for tool in ["work_orders", "stockpiles"] {
        let mut responses = BTreeMap::new();
        for mode in ["index", "summary", "full", "full_25"] {
            let normalize = |text: &str| {
                let mut result: Value = serde_json::from_str(text).unwrap();
                if tool == "work_orders" {
                    restore_work_order_lists(&mut result);
                } else {
                    restore_stockpile_lists(&mut result);
                }
                result
            };
            let response = normalize(fixtures[tool][mode].as_str().unwrap());
            responses.insert(mode, response.to_string());
        }
        let full = &responses["full"];
        let full_tokens = tokenx_rs::estimate_token_count(full);
        for (mode, maximum_percent) in [("summary", 50), ("index", 25)] {
            let compact = &responses[mode];
            let compact_tokens = tokenx_rs::estimate_token_count(compact);
            assert!(
                compact.len() * 100 <= full.len() * maximum_percent,
                "{tool}/{mode}: {} bytes versus {} full bytes",
                compact.len(),
                full.len()
            );
            assert!(
                compact_tokens * 100 <= full_tokens * maximum_percent,
                "{tool}/{mode}: {compact_tokens} tokens versus {full_tokens} full tokens"
            );
        }
        println!(
            "{tool}: bytes index/summary/full/full25 = {}/{}/{}/{}; tokens = {}/{}/{}/{}",
            responses["index"].len(),
            responses["summary"].len(),
            full.len(),
            responses["full_25"].len(),
            tokenx_rs::estimate_token_count(&responses["index"]),
            tokenx_rs::estimate_token_count(&responses["summary"]),
            full_tokens,
            tokenx_rs::estimate_token_count(&responses["full_25"]),
        );
    }
}

#[test]
fn empty_workshop_job_wait_reasons_are_restored() {
    let mut result = json!({
        "workshops": [
            {
                "jobs": [
                    {
                        "wait_reasons": {},
                        "flags": {},
                        "requirements": {}
                    }
                ]
            }
        ]
    });

    restore_workshop_lists(&mut result);

    assert_eq!(result["workshops"][0]["jobs"][0]["wait_reasons"], json!([]));
    assert_eq!(result["workshops"][0]["jobs"][0]["flags"], json!([]));
}

#[test]
fn should_preserve_nested_workshop_links_without_adding_top_level_fields() {
    let mut result = json!({
        "workshops": [{
            "jobs": {},
            "stockpile_links": {
                "give_to_stockpiles": {},
                "take_from_stockpiles": {},
                "give_to_workshops": {},
                "take_from_workshops": {}
            }
        }, {
            "jobs": [],
            "stockpile_links": {
                "give_to_stockpiles": [{"id": 1}],
                "take_from_stockpiles": [{"id": 2}],
                "give_to_workshops": [{"id": 3}],
                "take_from_workshops": [{"id": 4}]
            }
        }]
    });

    restore_workshop_lists(&mut result);

    assert_eq!(
        result,
        json!({
            "workshops": [{
                "jobs": [],
                "stockpile_links": {
                    "give_to_stockpiles": [],
                    "take_from_stockpiles": [],
                    "give_to_workshops": [],
                    "take_from_workshops": []
                }
            }, {
                "jobs": [],
                "stockpile_links": {
                    "give_to_stockpiles": [{"id": 1}],
                    "take_from_stockpiles": [{"id": 2}],
                    "give_to_workshops": [{"id": 3}],
                    "take_from_workshops": [{"id": 4}]
                }
            }]
        })
    );
}

#[test]
fn should_report_job_wait_reasons_as_signals() {
    let workshops = vec![json!({
        "id": 10,
        "name": "Smelter",
        "jobs": [
            {
                "id": 4,
                "order_id": 7,
                "reaction": "MAKE_IRON_BARS",
                "requirements": [{"material": "IRON"}],
                "wait_reasons": ["waiting_for_required_items"]
            },
            {"id": 5, "order_id": 8, "reaction": "OTHER"}
        ]
    })];
    let work_orders = vec![
        json!({"id": 7, "name": "Make bars", "order_conditions": []}),
        json!({"id": 8, "name": "Other order", "order_conditions": []}),
    ];

    let signals = production_block_signals(&workshops, &work_orders);
    assert_eq!(signals[0]["signal"], "wait_reason");
    assert_eq!(signals[0]["value"], "waiting_for_required_items");
}

#[test]
fn should_surface_unsatisfied_manager_order_conditions_as_signals() {
    let workshops = vec![json!({
        "id": 10,
        "name": "Smelter",
        "jobs": [{"id": 4, "order_id": 7, "wait_reasons": [], "remaining_dimension": 0}]
    })];
    let work_orders = vec![json!({
        "id": 7,
        "workshop_id": 10,
        "is_active": true,
        "is_validated": true,
        "order_conditions": [{"condition": "completed", "satisfied": false}]
    })];

    let signals = production_block_signals(&workshops, &work_orders);
    assert_eq!(signals.len(), 1);
    assert_eq!(signals[0]["signal"], "unsatisfied_order_condition");
    assert_eq!(signals[0]["condition"], "completed");
}

#[test]
fn should_restore_empty_candidate_stock_lists_in_diagnostics() {
    let mut result = json!({
        "workshops": [{"input_stockpiles": {}, "output_stockpiles": {}, "jobs": [
            {"requirements": [{"flags": {}, "stock": {"stockpiles": {}}}]}
        ]}],
        "work_orders": [{"requirements": [{"flags": {}, "stock": {"stockpiles": {}}}]}]
    });

    restore_production_stock_lists(&mut result);

    assert_eq!(result["workshops"][0]["input_stockpiles"], json!([]));
    assert_eq!(result["workshops"][0]["output_stockpiles"], json!([]));
    assert_eq!(
        result["workshops"][0]["jobs"][0]["requirements"][0]["stock"]["stockpiles"],
        json!([])
    );
    assert_eq!(
        result["work_orders"][0]["requirements"][0]["stock"]["stockpiles"],
        json!([])
    );
}

#[test]
fn should_restore_nested_empty_stockpile_link_lists() {
    let mut result = json!({
        "stockpiles": [{
            "stockpile_links": {
                "give_to_stockpiles": {},
                "take_from_stockpiles": [],
                "give_to_workshops": {},
                "take_from_workshops": []
            }
        }]
    });

    restore_stockpile_lists(&mut result);

    assert_eq!(
        result["stockpiles"][0]["stockpile_links"]["give_to_stockpiles"],
        json!([])
    );
    assert_eq!(
        result["stockpiles"][0]["stockpile_links"]["give_to_workshops"],
        json!([])
    );
}

#[test]
fn empty_reaction_definition_lists_are_restored() {
    let mut result = json!({
        "reactions": [
            {
                "allowed_buildings": {},
                "reagents": [{
                    "flags": {},
                    "reagent_flags": {},
                    "contains": {}
                }],
                "products": {},
                "flags": {}
            }
        ]
    });

    restore_reaction_lists(&mut result);

    assert_eq!(result["reactions"][0]["allowed_buildings"], json!([]));
    assert_eq!(result["reactions"][0]["reagents"][0]["flags"], json!([]));
    assert_eq!(
        result["reactions"][0]["reagents"][0]["reagent_flags"],
        json!([])
    );
    assert_eq!(result["reactions"][0]["reagents"][0]["contains"], json!([]));
    assert_eq!(result["reactions"][0]["products"], json!([]));
    assert_eq!(result["reactions"][0]["flags"], json!([]));
}

#[test]
fn version_preflight_warns_when_either_version_differs() {
    assert_eq!(
        version_mismatch_warning(Some("53.18"), Some("53.18-r1")),
        None
    );
    assert!(version_mismatch_warning(Some("53.17"), Some("53.18-r1"))
        .unwrap()
        .contains("Dwarf Fortress 53.17"));
    assert!(version_mismatch_warning(Some("53.18"), Some("53.17-r1"))
        .unwrap()
        .contains("DFHack 53.17-r1"));
    assert!(version_mismatch_warning(None, None)
        .unwrap()
        .contains("could not be verified"));
}

/// Unwraps the next broadcast event, expecting it to be a new message.
fn try_recv_added(
    receiver: &mut tokio::sync::broadcast::Receiver<crate::notifications::HistoryEvent>,
) -> DisplayMessage {
    match receiver.try_recv().unwrap() {
        crate::notifications::HistoryEvent::Added(_, message) => message,
        other => panic!("expected Added, got {other:?}"),
    }
}

#[test]
fn version_warning_is_notified_only_when_it_changes() {
    let history = NotificationHistory::new();
    let mut notifications_rx = history.subscribe(None).1;
    let notifier = Notifier::new(history);
    let first_warning = Some("first warning".to_owned());
    let mut previous_warning = None;

    notify_version_warning(first_warning.clone(), &mut previous_warning, &notifier);
    assert_eq!(
        try_recv_added(&mut notifications_rx),
        DisplayMessage::new(DisplayMessageKind::Warning, "first warning")
    );

    notify_version_warning(first_warning.clone(), &mut previous_warning, &notifier);
    assert!(notifications_rx.try_recv().is_err());

    let changed_warning = Some("changed warning".to_owned());
    notify_version_warning(changed_warning, &mut previous_warning, &notifier);
    assert_eq!(
        try_recv_added(&mut notifications_rx),
        DisplayMessage::new(DisplayMessageKind::Warning, "changed warning")
    );

    notify_version_warning(None, &mut previous_warning, &notifier);
    notify_version_warning(first_warning, &mut previous_warning, &notifier);
    assert_eq!(
        try_recv_added(&mut notifications_rx),
        DisplayMessage::new(DisplayMessageKind::Warning, "first warning")
    );
}

#[test]
fn lua_pause_result_must_be_a_boolean() {
    assert_eq!(parse_lua_boolean_result("true", "pause"), Ok(true));
    assert_eq!(parse_lua_boolean_result("false", "pause"), Ok(false));
    assert!(parse_lua_boolean_result("", "pause").is_err());
    assert!(parse_lua_boolean_result("true\nerror", "pause").is_err());
}
