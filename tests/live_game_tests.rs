//! Interactive tests that talk to a running Dwarf Fortress with DFHack.
//!
//! These are all `#[ignore]`d so `cargo test` skips them. Run them with:
//!
//! ```text
//! cargo test --test live_game_tests -- --ignored --nocapture --test-threads=1
//! cargo test --test live_game_tests -- --ignored --nocapture creature_raws
//! ```
//!
//! The game must be running with DFHack's remote server reachable on
//! `127.0.0.1:5000` (override with the `DFHACK_PORT` environment variable).
//!
//! The typed tests use `dfhack-remote`, which decodes replies with prost; one
//! string that is not valid UTF-8 (DFHack sometimes sends CP437) fails the
//! whole reply. The `raw_*` tests bypass prost, walk the protobuf wire format
//! by hand and report every string field that is not valid UTF-8, with its
//! field-number path (for example `1.8.20`).

use dfcompanion::notifications::{NotificationHistory, Notifier};
use dfhack_remote::{BlockRequest, EmptyMessage, ListRequest};
use prost_014::{Message as _, Name as _};
use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::net::TcpStream;

const PAGE: i32 = 10;
const MAX_CREATURE_RAWS: i32 = 5000;

fn connect() -> dfhack_remote::Client {
    dfhack_remote::connect().unwrap_or_else(|error| {
        panic!("Could not connect to DFHack (is the game running with remote enabled?): {error}")
    })
}

fn show<T>(label: &str, result: &Result<dfhack_remote::Reply<T>, dfhack_remote::Error>) -> bool {
    match result {
        Ok(_) => {
            println!("[ok]   {label}");
            true
        }
        Err(error) => {
            println!("[FAIL] {label}: {error}");
            false
        }
    }
}

#[test]
#[ignore = "requires a running game"]
fn version_info() {
    let mut client = connect();
    let version = client
        .remote_fortress_reader()
        .get_version_info()
        .expect("GetVersionInfo failed")
        .reply;
    println!(
        "DF {:?}, DFHack {:?}",
        version.dwarf_fortress_version, version.dfhack_version
    );
}

#[tokio::test]
#[ignore = "requires a running game with updated DFCompanion Lua modules"]
async fn should_list_deities_with_worshippers_matching_unit_relations() {
    use dfcompanion::ai_tools::execute_named;
    use dfcompanion::game_state::{GameState, LifecycleState, LifecycleStatus};
    use serde_json::{json, Value};

    let snapshot = connect()
        .core()
        .run_lua(dfhack_remote::CoreRunLuaRequest {
            module: "rpc.dfcompanion".to_owned(),
            function: "lifecycle_state_read_only".to_owned(),
            arguments: Vec::new(),
        })
        .expect("Could not query read-only lifecycle")
        .reply
        .value
        .concat();
    let snapshot: Value = serde_json::from_str(&snapshot).unwrap();
    let session_id = snapshot["session_id"].as_str().expect("No loaded fortress");
    let lifecycle = tokio::sync::watch::channel(LifecycleStatus {
        state: LifecycleState::MapLoaded,
        fortress_name: None,
        session_id: Some(session_id.to_owned()),
        fortress_persona_id: None,
    })
    .1;
    let game = GameState::new(Notifier::new(NotificationHistory::new()), lifecycle);
    let index: Value =
        serde_json::from_str(&execute_named(&game, "list_deities", json!({"limit": 1})).await)
            .unwrap();
    assert!(index.get("error").is_none(), "{index}");
    let deities = index["deities"]
        .as_array()
        .expect("Deities must be an array");
    let Some(deity) = deities.first() else {
        println!("No recorded deity relationships in this fortress; roster comparison skipped.");
        return;
    };
    assert!(deity.get("worshippers").is_none(), "{deity}");
    let deity_id = &deity["historical_figure_id"];
    let selected: Value = serde_json::from_str(
        &execute_named(
            &game,
            "list_deities",
            json!({"deity_id": deity_id, "worshippers_limit": 1}),
        )
        .await,
    )
    .unwrap();
    assert!(selected.get("error").is_none(), "{selected}");
    assert!(selected.to_string().len() <= 12 * 1024);
    let worshipper = &selected["deities"][0]["worshippers"][0];
    assert!(worshipper["name"].is_string(), "{selected}");
    let unit_id = &worshipper["unit_id"];
    let details: Value = serde_json::from_str(
        &execute_named(
            &game,
            "get_unit_details",
            json!({"unit_ids": [unit_id], "include": ["relations"]}),
        )
        .await,
    )
    .unwrap();
    assert!(details.get("error").is_none(), "{details}");
    let relations = details["units"][0]["relations"]["worshipped_deities"]
        .as_array()
        .expect("Missing unit deity relationships");
    assert!(
        relations
            .iter()
            .any(|link| link["historical_figure_id"] == *deity_id
                && link["link_strength"] == worshipper["link_strength"]),
        "{details} {selected}"
    );
    let filtered: Value = serde_json::from_str(
        &execute_named(
            &game,
            "list_deities",
            json!({"deity_id": deity_id, "unit_id": unit_id}),
        )
        .await,
    )
    .unwrap();
    assert!(filtered.get("error").is_none(), "{filtered}");
    assert_eq!(filtered["deities"][0]["matching_worshipper_count"], 1);
    assert_eq!(filtered["deities"][0]["worshippers"][0], *worshipper);
}

#[test]
#[ignore = "requires a running game"]
fn should_load_saved_chat_history_from_the_current_fortress() {
    use dfcompanion::game_state::{GameState, LifecycleState, LifecycleStatus};

    let lifecycle = tokio::sync::watch::channel(LifecycleStatus {
        state: LifecycleState::MapLoaded,
        fortress_name: None,
        session_id: None,
        fortress_persona_id: None,
    })
    .1;
    let game_state = GameState::new(Notifier::new(NotificationHistory::new()), lifecycle);
    let snapshot = game_state
        .query_lifecycle()
        .expect("Could not query the fortress");
    let session_id = snapshot.session_id.expect("No fortress session is loaded");
    if let Some(state) = game_state
        .load_chat_state(&session_id)
        .expect("Could not load saved chat history")
    {
        dfcompanion::ai::History::from_snapshot_json(&state)
            .expect("Saved chat history is invalid");
    }
}

#[test]
#[ignore = "requires a running game"]
fn should_retrieve_strange_mood_details_when_names_contain_df_encoded_text() {
    use dfcompanion::game_state::{GameState, LifecycleState, LifecycleStatus};

    reload_lua_module();
    let notifier = Notifier::new(NotificationHistory::new());
    let bootstrap = GameState::new(
        notifier.clone(),
        tokio::sync::watch::channel(LifecycleStatus::default()).1,
    );
    let session_id = bootstrap
        .query_lifecycle()
        .expect("Could not query the fortress")
        .session_id
        .expect("No fortress session is loaded");
    let lifecycle = tokio::sync::watch::channel(LifecycleStatus {
        state: LifecycleState::MapLoaded,
        fortress_name: None,
        session_id: Some(session_id),
        fortress_persona_id: None,
    })
    .1;
    let result = GameState::new(notifier, lifecycle)
        .strange_moods()
        .expect("Could not retrieve strange mood details");

    if let Some(moods) = result["moods"].as_array() {
        for mood in moods {
            let name = mood["name"].as_str().expect("Mood has no name");
            assert!(
                !name.contains('\u{fffd}'),
                "Mood name was corrupted: {name}"
            );
        }
    } else {
        assert_eq!(result["count"], 0, "{result}");
    }
}

#[test]
#[ignore = "requires a running game"]
fn creature_raws() {
    let mut client = connect();
    let result = client.remote_fortress_reader().get_creature_raws();
    if show("GetCreatureRaws", &result) {
        println!(
            "       {} creature raws",
            result.unwrap().reply.creature_raws.len()
        );
    } else {
        panic!("GetCreatureRaws failed");
    }
}

/// Pages through GetPartialCreatureRaws and bisects failing pages down to the
/// individual creature indices that cannot be decoded.
#[test]
#[ignore = "requires a running game"]
fn creature_raws_paged() {
    let mut client = connect();
    let mut bad = Vec::new();
    let mut start = 0;
    while start < MAX_CREATURE_RAWS {
        let end = start + PAGE;
        match partial_raws(&mut client, start, end) {
            Ok(0) => break,
            Ok(_) => {}
            Err(error) => {
                println!("[FAIL] page {start}..{end}: {error}; bisecting");
                bisect(&mut client, start, end, &mut bad);
            }
        }
        start = end;
    }
    for (index, error) in &bad {
        println!("creature raw index {index} fails to decode: {error}");
    }
    assert!(
        bad.is_empty(),
        "{} creature raws failed to decode",
        bad.len()
    );
}

fn partial_raws(
    client: &mut dfhack_remote::Client,
    start: i32,
    end: i32,
) -> Result<usize, dfhack_remote::Error> {
    client
        .remote_fortress_reader()
        .get_partial_creature_raws(ListRequest {
            list_start: Some(start),
            list_end: Some(end),
        })
        .map(|reply| reply.reply.creature_raws.len())
}

fn bisect(client: &mut dfhack_remote::Client, start: i32, end: i32, bad: &mut Vec<(i32, String)>) {
    let Err(error) = partial_raws(client, start, end) else {
        return;
    };
    if end - start <= 1 {
        bad.push((start, error.to_string()));
        return;
    }
    let mid = start + (end - start) / 2;
    bisect(client, start, mid, bad);
    bisect(client, mid, end, bad);
}

#[test]
#[ignore = "requires a running game"]
fn unit_lists() {
    let mut client = connect();
    let all = client.remote_fortress_reader().get_unit_list();
    let all_ok = show("GetUnitList", &all);
    if let Ok(reply) = &all {
        println!("       {} units", reply.reply.creature_list.len());
    }
    let inside = client
        .remote_fortress_reader()
        .get_unit_list_inside(whole_map_request());
    let inside_ok = show("GetUnitListInside", &inside);
    if let Ok(reply) = &inside {
        println!("       {} units", reply.reply.creature_list.len());
    }
    assert!(all_ok && inside_ok, "a unit list call failed");
}

#[test]
#[ignore = "requires a running game"]
fn material_and_item_lists() {
    let mut client = connect();
    let mut ok = true;
    ok &= show(
        "GetMaterialList",
        &client.remote_fortress_reader().get_material_list(),
    );
    ok &= show(
        "GetGrowthList",
        &client.remote_fortress_reader().get_growth_list(),
    );
    ok &= show(
        "GetItemList",
        &client.remote_fortress_reader().get_item_list(),
    );
    ok &= show(
        "GetPlantRaws",
        &client.remote_fortress_reader().get_plant_raws(),
    );
    assert!(ok, "a list call failed");
}

/// Refresh query modules without invalidating the plugin's fortress session.
/// DFHack caches reqscript modules by path, so drop their cache entries (except
/// lifecycle, which holds the session state) and reload the RPC facade.
fn reload_lua_module() {
    let mut client = connect();
    client
        .core()
        .run_command(dfhack_remote::CoreRunCommandRequest {
            command: "lua".to_owned(),
            arguments: vec![
                "local scripts = dfhack.internal.scripts; for path in pairs(scripts) do if path:match('internal[\\\\/]dfcompanion[\\\\/]') and not path:match('lifecycle%.lua$') then scripts[path] = nil end end; package.loaded['rpc.dfcompanion'] = reqscript('internal/dfcompanion/rpc.dfcompanion')"
                    .to_owned(),
            ],
        })
        .expect("Could not remotely reload the DFCompanion Lua module");
}

/// Finds a revealed door and a hidden tile, if the current map has them.
fn map_test_tiles() -> serde_json::Value {
    let mut client = connect();
    let response = client
        .core()
        .run_command(dfhack_remote::CoreRunCommandRequest {
            command: "lua".to_owned(),
            arguments: vec![r#"
                local zoff = df.global.world.map.region_z - 100
                local door, hidden
                for _, b in ipairs(df.global.world.buildings.all) do
                    if b:getType() == df.building_type.Door then
                        local flags = dfhack.maps.getTileFlags(b.centerx, b.centery, b.z)
                        if flags and not flags.hidden then
                            door = {x = b.centerx, y = b.centery, z = b.z + zoff}
                            break
                        end
                    end
                end
                for _, block in ipairs(df.global.world.map.map_blocks) do
                    for x = 0, 15 do
                        for y = 0, 15 do
                            if block.designation[x][y].hidden then
                                hidden = {x = block.map_pos.x + x, y = block.map_pos.y + y,
                                          z = block.map_pos.z + zoff}
                                break
                            end
                        end
                        if hidden then break end
                    end
                    if hidden then break end
                end
                print(require('json').encode({door = door or false, hidden = hidden or false}))
            "#
            .to_owned()],
        })
        .expect("Could not find map test tiles");
    let output: String = response
        .fragments
        .iter()
        .map(|part| part.text.as_str())
        .collect();
    serde_json::from_str(output.trim()).expect("Could not parse map test tiles")
}

#[tokio::test]
#[ignore = "requires a running game"]
async fn should_return_readable_names_when_listing_residents_and_requesting_details() {
    use dfcompanion::ai_tools::execute_named;
    use dfcompanion::game_state::{GameState, LifecycleState, LifecycleStatus};

    reload_lua_module();
    let notifier = Notifier::new(NotificationHistory::new());
    let bootstrap = GameState::new(
        notifier.clone(),
        tokio::sync::watch::channel(LifecycleStatus::default()).1,
    );
    let session_id = bootstrap
        .query_lifecycle()
        .expect("Could not query the fortress")
        .session_id
        .expect("No fortress session is loaded");
    let lifecycle = tokio::sync::watch::channel(LifecycleStatus {
        state: LifecycleState::MapLoaded,
        fortress_name: None,
        session_id: Some(session_id),
        fortress_persona_id: None,
    })
    .1;
    let game = GameState::new(notifier, lifecycle);

    for tool in [
        "list_residents",
        "list_pets_livestock",
        "list_other_creatures",
    ] {
        let list: serde_json::Value = serde_json::from_str(
            &execute_named(&game, tool, serde_json::json!({"limit": 50})).await,
        )
        .unwrap();
        assert!(list.get("error").is_none(), "{list}");
        let rows = list["creatures"].as_array().unwrap();
        let row = if tool == "list_residents" {
            rows.iter()
                .find(|row| {
                    row["name"]
                        .as_str()
                        .is_some_and(|name| name.to_lowercase().contains("necromancer"))
                })
                .or_else(|| rows.first())
        } else {
            rows.first()
        };
        let Some(row) = row else {
            assert_ne!(tool, "list_residents", "The fortress has no residents");
            continue;
        };
        let id = row["id"].as_i64().unwrap();
        let details: serde_json::Value = serde_json::from_str(
            &execute_named(
                &game,
                "get_unit_details",
                serde_json::json!({"unit_ids": [id]}),
            )
            .await,
        )
        .unwrap();
        let readable = details["units"][0]["readable_name"]
            .as_str()
            .expect("Details should include a readable name");
        assert!(!readable.is_empty(), "{details}");
        assert!(!readable.contains('\u{fffd}'), "{details}");
        if tool == "list_residents" {
            assert_eq!(row["name"], readable, "{list}");
            assert!(row.get("readable_name").is_none(), "{list}");
            let unadorned = details["units"][0]["name"]
                .as_str()
                .expect("Resident details should include an unadorned name");
            assert!(readable.starts_with(unadorned), "{details}");
            if readable.to_lowercase().contains("necromancer") {
                assert!(
                    !unadorned.to_lowercase().contains("necromancer"),
                    "{details}"
                );
            }
            let term = if readable.to_lowercase().contains("necromancer") {
                "necromancer"
            } else {
                readable
            };
            let search: serde_json::Value = serde_json::from_str(
                &execute_named(&game, tool, serde_json::json!({"search": term})).await,
            )
            .unwrap();
            assert!(
                search["creatures"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|candidate| candidate["id"] == id),
                "{search}"
            );
        }
    }
}

/// Exercises the installed stockpile reader with local settings, not live pile edits.
fn stockpile_filter_fixture(setup: &str) -> serde_json::Value {
    let script = format!(
        r#"
        local settings, raw_material_count
        local ok, result = xpcall(function()
            {setup}
            local pile = {{
                id = 1, name = 'Filter fixture', x1 = 0, x2 = 0,
                y1 = 0, y2 = 0, z = 0, room = {{}}, settings = settings,
                stockpile_flag = {{use_links_only = false}},
                getStockpileLinks = function() return nil end,
            }}
            local environment = setmetatable({{
                df = {{global = {{world = {{
                    raws = df.global.world.raws,
                    buildings = {{other = {{STOCKPILE = {{pile}}}}}},
                }}}}}},
                dfhack = setmetatable({{buildings = {{
                    getName = function(building) return building.name end,
                    getStockpileContents = function() return {{}} end,
                }}}}, {{__index = dfhack}}),
            }}, {{__index = _ENV}})
            local path = assert(dfhack.findScript('internal/dfcompanion/places'))
            assert(loadfile(path, 't', environment))()
            local places = environment
            local page = require('json').decode(places.list_stockpiles('', '', 0, 1, 'full'))
            return {{pile = page.stockpiles[1], raw_material_count = raw_material_count}}
        end, debug.traceback)
        if settings and settings.delete then settings:delete() end
        if not ok then error(result) end
        print(require('json').encode(result))
        "#
    );
    let response = connect()
        .core()
        .run_command(dfhack_remote::CoreRunCommandRequest {
            command: "lua".to_owned(),
            arguments: vec![script],
        })
        .expect("Could not run stockpile filter fixture");
    let output: String = response
        .fragments
        .iter()
        .map(|part| part.text.as_str())
        .collect();
    serde_json::from_str(output.trim())
        .unwrap_or_else(|error| panic!("Invalid stockpile fixture reply: {error}: {output}"))
}

#[test]
#[ignore = "requires a running game with fortress raws loaded"]
fn should_count_numeric_stockpile_selectors_without_treating_zero_as_enabled() {
    let result = stockpile_filter_fixture(
        r#"
        settings = {
            flags = {animals = true},
            animals = {enabled = {0, 1, false, true}, empty_cages = true, empty_traps = false},
        }
        "#,
    );
    assert_eq!(
        result["pile"]["subfilters"]["animals"],
        serde_json::json!({
            "enabled": {"enabled": 2, "total": 4},
            "empty_cages": true, "empty_traps": false,
        }),
        "{result}"
    );
}

#[test]
#[ignore = "requires a running game with fortress raws loaded"]
fn should_exclude_unused_material_slots_when_a_stone_stockpile_is_restricted() {
    let result = stockpile_filter_fixture(
        r#"
        settings = df.stockpile_settings:new()
        settings.flags.stone = true
        raw_material_count = #df.global.world.raws.inorganics.all
        settings.stone.mats:resize(raw_material_count)
        for i = 0, raw_material_count - 1 do settings.stone.mats[i] = 0 end
        settings.stone.mats[assert(dfhack.matinfo.find('INORGANIC:IRON')).index] = 1
        settings.stone.mats[assert(dfhack.matinfo.find('INORGANIC:LIMESTONE')).index] = 1
        "#,
    );
    let stone = &result["pile"]["subfilters"]["stone"]["mats"];
    assert_eq!(stone["enabled"], 1, "{result}");
    assert_eq!(
        stone["selected_materials"],
        serde_json::json!(["limestone"]),
        "{result}"
    );
    assert_eq!(stone["more_selected_materials"], 0, "{result}");
    assert!(stone["ignored_entries"].as_u64().unwrap() > 0, "{result}");
    assert_eq!(
        stone["total"].as_u64().unwrap() + stone["ignored_entries"].as_u64().unwrap(),
        result["raw_material_count"].as_u64().unwrap(),
        "{result}"
    );
}

#[test]
#[ignore = "requires a running game with fortress raws loaded"]
fn should_bound_selected_stone_names_when_a_stockpile_accepts_many_materials() {
    let result = stockpile_filter_fixture(
        r#"
        settings = df.stockpile_settings:new()
        settings.flags.stone = true
        raw_material_count = #df.global.world.raws.inorganics.all
        settings.stone.mats:resize(raw_material_count)
        for i = 0, raw_material_count - 1 do settings.stone.mats[i] = 1 end
        settings.stone.mats[assert(dfhack.matinfo.find('INORGANIC:LIMESTONE')).index] = 0
        "#,
    );
    let stone = &result["pile"]["subfilters"]["stone"]["mats"];
    let named = stone["selected_materials"].as_array().unwrap().len() as u64;
    let enabled = stone["enabled"].as_u64().unwrap();
    assert_eq!(named, enabled.min(10), "{result}");
    assert_eq!(
        stone["more_selected_materials"].as_u64().unwrap(),
        enabled - named,
        "{result}"
    );
    assert_eq!(enabled + 1, stone["total"].as_u64().unwrap(), "{result}");
}

#[tokio::test]
#[ignore = "requires a running game"]
async fn should_diagnose_an_exact_order_through_the_tool_dispatcher() {
    use dfcompanion::ai_tools::execute_named;
    use dfcompanion::game_state::{GameState, LifecycleState, LifecycleStatus};

    reload_lua_module();
    let notifier = Notifier::new(NotificationHistory::new());
    let session_id = GameState::new(
        notifier.clone(),
        tokio::sync::watch::channel(LifecycleStatus::default()).1,
    )
    .query_lifecycle()
    .expect("Could not query the fortress")
    .session_id
    .expect("No fortress session is loaded");
    let lifecycle = tokio::sync::watch::channel(LifecycleStatus {
        state: LifecycleState::MapLoaded,
        fortress_name: None,
        session_id: Some(session_id),
        fortress_persona_id: None,
    })
    .1;
    let game = GameState::new(notifier, lifecycle);
    let orders = game
        .list_work_orders(None, 0, 50, dfcompanion::game_state::ListDetail::Full, None)
        .unwrap();
    let orders = orders["work_orders"].as_array().unwrap();
    let Some(order) = orders
        .iter()
        .find(|order| {
            order["requirements"]
                .as_array()
                .is_some_and(|requirements| !requirements.is_empty())
        })
        .or_else(|| orders.first())
    else {
        println!("No manager orders in the loaded fortress");
        return;
    };
    let order_id = order["id"].as_i64().unwrap();
    let text = execute_named(
        &game,
        "diagnose_production_block",
        serde_json::json!({"order_id": order_id}),
    )
    .await;
    let result: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(result["work_orders"][0]["id"], order_id, "{result}");
    assert_eq!(
        result["source_coverage"]["work_orders"]["total_matching"], 1,
        "{result}"
    );
    assert!(result["signals"].is_array(), "{result}");
    if let Some(requirements) = result["work_orders"][0]["requirements"].as_array() {
        for requirement in requirements {
            assert!(requirement["stock"]["status"].is_string(), "{requirement}");
            assert_eq!(
                requirement["stock"]["eligibility"], "unknown",
                "{requirement}"
            );
            assert_eq!(
                requirement["stock"]["pathability"], "unknown",
                "{requirement}"
            );
            if requirement["stock"]["status"] == "candidate_stock" {
                assert!(
                    requirement["stock"]["stockpiles"].is_array(),
                    "{requirement}"
                );
            }
        }
    }
}

/// Every AI tool, through the same dispatcher the model uses.
#[tokio::test]
#[ignore = "requires a running game"]
async fn ai_tools_end_to_end() {
    use dfcompanion::ai_tools::execute_named;
    reload_lua_module();
    let history = NotificationHistory::new();
    let session_id = dfcompanion::game_state::GameState::new(
        Notifier::new(NotificationHistory::new()),
        tokio::sync::watch::channel(dfcompanion::game_state::LifecycleStatus::default()).1,
    )
    .query_lifecycle()
    .expect("Could not query the fortress")
    .session_id
    .expect("No fortress session is loaded");
    let status = |session_id: &str| dfcompanion::game_state::LifecycleStatus {
        state: dfcompanion::game_state::LifecycleState::MapLoaded,
        fortress_name: None,
        session_id: Some(session_id.to_owned()),
        fortress_persona_id: None,
    };
    let stale_state = dfcompanion::game_state::GameState::new(
        Notifier::new(NotificationHistory::new()),
        tokio::sync::watch::channel(status("stale")).1,
    );
    let stale = execute_named(&stale_state, "get_fortress_overview", serde_json::json!({})).await;
    assert!(stale.contains("\"error\""), "{stale}");
    let lifecycle = tokio::sync::watch::channel(status(&session_id)).1;
    let game_state = dfcompanion::game_state::GameState::new(Notifier::new(history), lifecycle);
    let call = |name: &'static str, args: serde_json::Value| {
        let game_state = game_state.clone();
        async move {
            let text = execute_named(&game_state, name, args).await;
            println!("{name}: {text}");
            serde_json::from_str::<serde_json::Value>(&text).unwrap()
        }
    };
    let overview = call("get_fortress_overview", serde_json::json!({})).await;
    assert!(overview.get("error").is_none(), "{overview}");
    let geometry = call("get_fortress_geometry", serde_json::json!({})).await;
    assert!(geometry.get("error").is_none(), "{geometry}");
    let viewport_z = geometry["view_position"]["z"]
        .as_i64()
        .expect("geometry overview should report the viewport UI z");
    let viewport_plan = call(
        "get_floor_plan",
        serde_json::json!({"z": viewport_z, "width": 32, "height": 32}),
    )
    .await;
    assert!(
        match &viewport_plan["symbol_counts"]["?"] {
            serde_json::Value::Null => true,
            item => item.as_u64().unwrap() < 32 * 32,
        },
        "the default plan should center on the visible viewport, not its top-left: {viewport_plan}"
    );
    let tiles = map_test_tiles();
    match &tiles["door"] {
        serde_json::Value::Object(_) => {
            let visible_door = call("inspect_tile", tiles["door"].clone()).await;
            assert_eq!(visible_door["hidden"], false, "{visible_door}");
            assert_eq!(
                visible_door["buildings"][0]["type"], "door",
                "{visible_door}"
            );
            assert!(
                visible_door["buildings"][0]["state"]["closed"].is_boolean(),
                "{visible_door}"
            );
        }
        serde_json::Value::Bool(false) => {
            println!("No visible door; skipping door-specific inspection.");
        }
        value => panic!("Invalid door position: {value}"),
    }
    match &tiles["hidden"] {
        serde_json::Value::Object(_) => {
            let hidden_tile = call("inspect_tile", tiles["hidden"].clone()).await;
            assert_eq!(hidden_tile["hidden"], true, "{hidden_tile}");
            assert!(hidden_tile.get("tile").is_none(), "{hidden_tile}");
            assert!(hidden_tile.get("buildings").is_none(), "{hidden_tile}");
        }
        serde_json::Value::Bool(false) => {
            println!("No hidden tile; skipping redaction inspection.")
        }
        value => panic!("Invalid hidden tile position: {value}"),
    }
    let pile_page = call("list_stockpiles", serde_json::json!({"limit": 1})).await;
    assert_eq!(pile_page["detail"], "summary", "{pile_page}");
    let pile = &pile_page["stockpiles"][0];
    assert!(pile.get("subfilters").is_none(), "{pile}");
    assert!(pile.get("stockpile_links").is_none(), "{pile}");
    let selected_pile = call(
        "list_stockpiles",
        serde_json::json!({"id": pile["id"], "detail": "full"}),
    )
    .await;
    assert_eq!(selected_pile["total_matching"], 1, "{selected_pile}");
    assert_eq!(selected_pile["stockpiles"][0]["id"], pile["id"]);
    assert!(
        selected_pile["stockpiles"][0]["subfilters"].is_object(),
        "{selected_pile}"
    );
    let z = pile["z"]
        .as_i64()
        .expect("stockpile should report its UI z");
    let x = (pile["x1"].as_i64().unwrap() + pile["x2"].as_i64().unwrap()) / 2;
    let y = (pile["y1"].as_i64().unwrap() + pile["y2"].as_i64().unwrap()) / 2;
    let plan = call(
        "get_floor_plan",
        serde_json::json!({"z": z, "x": x, "y": y, "width": 32, "height": 32}),
    )
    .await;
    assert!(plan.get("error").is_none(), "{plan}");
    assert_eq!(plan["rows"].as_array().unwrap().len(), 32, "{plan}");
    assert_eq!(
        plan["rows"][0].as_str().unwrap().chars().count(),
        32,
        "{plan}"
    );
    assert!(plan["places"].is_array(), "{plan}");
    let mut first_id = None;
    let mut first_pet_id = None;
    for tool in [
        "list_residents",
        "list_pets_livestock",
        "list_other_creatures",
        "list_dead_missing",
    ] {
        let list = call(tool, serde_json::json!({"limit": 5})).await;
        assert!(list.get("error").is_none(), "{list}");
        if first_id.is_none() {
            first_id = list["creatures"][0]["id"].as_i64();
        }
        if tool == "list_pets_livestock" && first_pet_id.is_none() {
            first_pet_id = list["creatures"][0]["id"].as_i64();
        }
    }
    let work_details = call("list_work_details", serde_json::json!({"limit": 50})).await;
    assert!(work_details.get("error").is_none(), "{work_details}");
    assert!(work_details["work_details"].is_array(), "{work_details}");
    for detail in work_details["work_details"].as_array().unwrap() {
        assert!(detail["index"].is_u64(), "{detail}");
        assert!(detail["name"].is_string(), "{detail}");
        assert!(detail["assignment_mode"].is_string(), "{detail}");
        assert!(detail["labors"].is_array(), "{detail}");
        assert!(detail["assigned_count"].is_u64(), "{detail}");
        assert!(detail["assigned_units"].is_array(), "{detail}");
        assert_eq!(
            detail["assigned_count"].as_u64().unwrap() as usize,
            detail["assigned_units"].as_array().unwrap().len(),
            "{detail}"
        );
        for unit in detail["assigned_units"].as_array().unwrap() {
            assert!(unit["specialized"].is_boolean(), "{unit}");
        }
    }
    if let Some(labor) = work_details["work_details"][0]["labors"][0].as_str() {
        let by_labor = call(
            "list_work_details",
            serde_json::json!({"labor": labor, "limit": 50}),
        )
        .await;
        assert!(by_labor.get("error").is_none(), "{by_labor}");
        assert_eq!(by_labor["labor"], labor, "{by_labor}");
        assert!(
            by_labor["work_details"]
                .as_array()
                .unwrap()
                .iter()
                .all(|detail| detail["labors"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|value| value.as_str() == Some(labor))),
            "{by_labor}"
        );
        let coverage = call(
            "get_labor_coverage",
            serde_json::json!({"labor": labor, "limit": 50}),
        )
        .await;
        assert!(coverage.get("error").is_none(), "{coverage}");
        assert_eq!(coverage["labor"], labor, "{coverage}");
        assert!(coverage["covering_details"].is_array(), "{coverage}");
        assert!(coverage["residents"].is_array(), "{coverage}");
        assert!(
            coverage["enabled_count"].as_u64().unwrap() as usize
                >= coverage["residents"].as_array().unwrap().len(),
            "{coverage}"
        );
        let candidates = call(
            "find_candidates",
            serde_json::json!({"coverage_labor": labor, "limit": 5}),
        )
        .await;
        assert!(candidates.get("error").is_none(), "{candidates}");
        for candidate in candidates["candidates"].as_array().unwrap() {
            let observed = candidate["coverage"]["other_enabled"].as_u64().unwrap();
            let own = u64::from(candidate["coverage"]["labor_enabled"].as_bool().unwrap());
            assert_eq!(observed + own, coverage["enabled_count"].as_u64().unwrap());
        }
    }
    let bad_labor = call(
        "list_work_details",
        serde_json::json!({"labor": "not_a_real_labor"}),
    )
    .await;
    assert!(
        bad_labor["error"]
            .as_str()
            .unwrap_or_default()
            .contains("Unknown labor"),
        "{bad_labor}"
    );
    let work_orders = call(
        "list_work_orders",
        serde_json::json!({"limit": 50, "detail": "full"}),
    )
    .await;
    assert!(work_orders.get("error").is_none(), "{work_orders}");
    assert!(work_orders["work_orders"].is_array(), "{work_orders}");
    for order in work_orders["work_orders"].as_array().unwrap() {
        assert!(order["id"].is_i64(), "{order}");
        assert!(order["name"].is_string(), "{order}");
        assert!(order["amount_left"].is_i64(), "{order}");
        assert!(order["amount_total"].is_i64(), "{order}");
        assert!(order["is_active"].is_boolean(), "{order}");
        assert!(order["is_validated"].is_boolean(), "{order}");
        assert!(order["frequency"].is_string(), "{order}");
        assert!(order["item_condition_count"].is_u64(), "{order}");
        assert!(order["order_condition_count"].is_u64(), "{order}");
        assert!(order["item_conditions"].is_array(), "{order}");
        assert!(order["order_conditions"].is_array(), "{order}");
        assert!(order["item_conditions_truncated"].is_boolean(), "{order}");
        assert!(order["order_conditions_truncated"].is_boolean(), "{order}");
        assert!(
            order["item_conditions"].as_array().unwrap().len() <= 10,
            "{order}"
        );
        assert!(
            order["order_conditions"].as_array().unwrap().len() <= 10,
            "{order}"
        );
        assert_eq!(
            order["item_conditions_truncated"],
            serde_json::json!(
                order["item_condition_count"].as_u64().unwrap()
                    > order["item_conditions"].as_array().unwrap().len() as u64
            ),
            "{order}"
        );
        for condition in order["item_conditions"].as_array().unwrap() {
            assert!(condition["comparison"].is_string(), "{condition}");
            assert!(condition["quantity"].is_i64(), "{condition}");
            assert!(condition["flags"].is_array(), "{condition}");
            assert!(condition["role"].is_string(), "{condition}");
            let evaluation = &condition["evaluation"];
            match evaluation["status"].as_str() {
                Some("observed_stock") => {
                    assert!(evaluation["current_value"].is_u64(), "{condition}");
                    assert_eq!(evaluation["unit"], "items", "{condition}");
                    assert!(
                        evaluation["comparison_satisfied"].is_boolean(),
                        "{condition}"
                    );
                }
                Some("unevaluated") => assert!(evaluation["reason"].is_string(), "{condition}"),
                _ => panic!("missing condition evaluation: {condition}"),
            }
            if let Some(contains) = condition.get("contains") {
                assert!(contains.is_array(), "{condition}");
                assert!(contains.as_array().unwrap().len() <= 10, "{condition}");
            }
        }
        for condition in order["order_conditions"].as_array().unwrap() {
            assert!(condition["order_id"].is_i64(), "{condition}");
            assert!(condition["condition"].is_string(), "{condition}");
            assert!(condition["satisfied"].is_boolean(), "{condition}");
        }
    }
    let first_work_order_page = call("list_work_orders", serde_json::json!({"limit": 1})).await;
    assert_eq!(first_work_order_page["detail"], "summary");
    if let Some(order) = first_work_order_page["work_orders"]
        .as_array()
        .unwrap()
        .first()
    {
        assert!(order.get("item_conditions").is_none(), "{order}");
        assert!(order.get("requirements").is_none(), "{order}");
        let selected = call(
            "list_work_orders",
            serde_json::json!({"id": order["id"], "detail": "full"}),
        )
        .await;
        assert_eq!(selected["total_matching"], 1, "{selected}");
        assert_eq!(selected["work_orders"][0]["id"], order["id"]);
        assert!(
            selected["work_orders"][0]["item_conditions"].is_array(),
            "{selected}"
        );
    }
    assert!(
        first_work_order_page["work_orders"]
            .as_array()
            .unwrap()
            .len()
            <= 1,
        "{first_work_order_page}"
    );
    if work_orders["total_matching"].as_u64().unwrap() > 1 {
        assert_eq!(
            first_work_order_page["next_offset"], 1,
            "{first_work_order_page}"
        );
    }
    if let Some(name) = work_orders["work_orders"][0]["name"].as_str() {
        let matches = call(
            "list_work_orders",
            serde_json::json!({"search": name, "limit": 50}),
        )
        .await;
        assert!(matches.get("error").is_none(), "{matches}");
        assert!(
            matches["work_orders"]
                .as_array()
                .unwrap()
                .iter()
                .any(|order| order["name"] == name),
            "{matches}"
        );
    }
    if let Some(item_type) = work_orders["work_orders"]
        .as_array()
        .unwrap()
        .iter()
        .find_map(|order| {
            order["item_conditions"]
                .as_array()?
                .iter()
                .find_map(|condition| condition["item_type"].as_str())
        })
    {
        let matches = call(
            "list_work_orders",
            serde_json::json!({"search": item_type, "limit": 50, "detail": "full"}),
        )
        .await;
        assert!(matches.get("error").is_none(), "{matches}");
        assert!(
            matches["work_orders"]
                .as_array()
                .unwrap()
                .iter()
                .any(|order| order["item_conditions"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|condition| condition["item_type"] == item_type)),
            "{matches}"
        );
    }
    let first_work_page = call("list_work_details", serde_json::json!({"limit": 1})).await;
    assert_eq!(
        first_work_page["work_details"].as_array().unwrap().len(),
        1,
        "{first_work_page}"
    );
    if work_details["total_matching"].as_u64().unwrap() > 1 {
        assert_eq!(first_work_page["next_offset"], 1, "{first_work_page}");
    }
    if let Some(labor) = work_details["work_details"]
        .as_array()
        .unwrap()
        .iter()
        .find_map(|detail| detail["labors"].as_array()?.first()?.as_str())
    {
        let search = labor.replace('_', " ");
        let matches = call(
            "list_work_details",
            serde_json::json!({"search": search, "limit": 50}),
        )
        .await;
        assert!(matches.get("error").is_none(), "{matches}");
        assert!(
            matches["work_details"]
                .as_array()
                .unwrap()
                .iter()
                .all(|detail| {
                    detail["labors"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .any(|value| value.as_str() == Some(labor))
                }),
            "{matches}"
        );
    }
    if let Some(id) = first_id {
        let reply = call(
            "get_unit_details",
            serde_json::json!({"unit_ids": [id, 999_999_999], "include": ["skills", "attributes", "health", "mind", "inventory", "work"]}),
        )
        .await;
        assert!(reply.get("error").is_none(), "{reply}");
        assert_eq!(
            reply["not_found"],
            serde_json::json!([999_999_999]),
            "{reply}"
        );
        let details = &reply["units"][0];
        assert_eq!(details["id"].as_i64(), Some(id), "{details}");
        assert!(details["skills"].is_array(), "{details}");
        assert!(
            details["attributes"]["physical"]["strength"]["value"].is_i64(),
            "{details}"
        );
        assert!(details["health"]["wound_count"].is_i64(), "{details}");
        let inventory = &details["inventory"];
        assert!(inventory["total_items"].is_u64(), "{inventory}");
        assert!(inventory["returned_items"].is_u64(), "{inventory}");
        assert!(inventory["truncated"].is_boolean(), "{inventory}");
        assert!(inventory["items"].is_array(), "{inventory}");
        assert!(
            inventory["items"].as_array().unwrap().len() <= 20,
            "{inventory}"
        );
        assert_eq!(
            inventory["truncated"],
            serde_json::json!(
                inventory["total_items"].as_u64().unwrap()
                    > inventory["returned_items"].as_u64().unwrap()
            ),
            "{inventory}"
        );
        for item in inventory["items"].as_array().unwrap() {
            assert!(item["id"].is_i64(), "{item}");
            assert!(item["description"].is_string(), "{item}");
            assert!(item["item_type"].is_string(), "{item}");
            assert!(item["mode"].is_string(), "{item}");
        }
        let work = &details["work"];
        assert_eq!(work["applicable"], true, "{work}");
        assert!(work["specialized"].is_boolean(), "{work}");
        assert!(work["work_details"].is_array(), "{work}");
        assert!(work["enabled_labors"].is_array(), "{work}");
        assert!(work["active_automation"].is_array(), "{work}");
        assert_eq!(
            work["enabled_labor_count"].as_u64().unwrap() as usize,
            work["enabled_labors"].as_array().unwrap().len(),
            "{work}"
        );
        for labor in work["enabled_labors"].as_array().unwrap() {
            assert!(labor["name"].is_string(), "{labor}");
            assert!(labor["details"].is_array(), "{labor}");
            for detail in labor["details"].as_array().unwrap() {
                assert!(detail["index"].is_u64(), "{detail}");
                assert!(detail["applies_to_unit"].is_boolean(), "{detail}");
            }
        }
        for detail in work["work_details"].as_array().unwrap() {
            assert!(detail["index"].is_u64(), "{detail}");
            assert!(detail["name"].is_string(), "{detail}");
            assert!(detail["assignment_mode"].is_string(), "{detail}");
            assert!(detail["labors"].is_array(), "{detail}");
            assert!(detail["explicit_member"].is_boolean(), "{detail}");
        }
        let resident_work = call(
            "list_work_details",
            serde_json::json!({"unit_id": id, "limit": 50}),
        )
        .await;
        assert!(resident_work.get("error").is_none(), "{resident_work}");
        let resident_work_details = resident_work["work_details"].as_array().unwrap();
        assert!(
            resident_work_details.iter().all(|listed| {
                work["work_details"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|unit_detail| unit_detail["index"] == listed["index"])
                    .is_some_and(|unit_detail| {
                        unit_detail["explicit_member"]
                            == serde_json::json!(listed["assigned_units"]
                                .as_array()
                                .unwrap()
                                .iter()
                                .any(|member| member["id"].as_i64() == Some(id)))
                    })
            }),
            "{resident_work} {work}"
        );
        let unknown_resident = call(
            "list_work_details",
            serde_json::json!({"unit_id": 999_999_999}),
        )
        .await;
        assert!(
            unknown_resident["error"]
                .as_str()
                .unwrap_or_default()
                .contains("known living resident"),
            "{unknown_resident}"
        );
        for skill in details["skills"].as_array().unwrap() {
            assert!(
                skill["name"].is_string() && skill["class"].is_string(),
                "{skill}"
            );
            assert!(skill["level"].is_i64(), "{skill}");
            assert!(skill["experience"].is_i64(), "{skill}");
        }
        // The first id comes from the residents list when there are residents.
        let mind = &details["mind"];
        assert!(
            mind["mood"].is_string() && mind["recent_thoughts"].is_array(),
            "{mind}"
        );
        assert!(mind["unmet_needs"].is_array(), "{mind}");

        let plain = call("get_unit_details", serde_json::json!({"unit_ids": [id]})).await;
        assert!(plain["units"][0].get("skills").is_none(), "{plain}");
        let filtered = call(
            "get_unit_details",
            serde_json::json!({"unit_ids": [id], "include": ["skills"], "skill_class": "military_weapon", "min_skill_level": 1}),
        )
        .await;
        for skill in filtered["units"][0]["skills"].as_array().unwrap() {
            assert_eq!(skill["class"], "military_weapon", "{skill}");
        }
        if let Some(id) = first_pet_id {
            let details = call(
                "get_unit_details",
                serde_json::json!({"unit_ids": [id], "include": ["work"]}),
            )
            .await;
            assert_eq!(
                details["units"][0]["work"]["applicable"], false,
                "{details}"
            );
            assert!(
                details["units"][0]["work"]["work_details"].is_array(),
                "{details}"
            );
        }
    }
    let unknown = call(
        "get_unit_details",
        serde_json::json!({"unit_ids": [999_999_999]}),
    )
    .await;
    assert!(unknown.get("error").is_some(), "{unknown}");
    let found = call(
        "find_candidates",
        serde_json::json!({"skill_class": "military_weapon", "min_skill_level": 0, "adults_only": true, "healthy": true, "attribute": "strength", "limit": 3}),
    )
    .await;
    assert!(found.get("error").is_none(), "{found}");
    assert!(
        found["total_matching"].is_i64() && found["candidates"].is_array(),
        "{found}"
    );
    for candidate in found["candidates"].as_array().unwrap() {
        assert!(
            candidate["id"].is_i64() && candidate["attribute"]["value"].is_i64(),
            "{candidate}"
        );
        assert!(
            !candidate["matching_skills"].as_array().unwrap().is_empty(),
            "{candidate}"
        );
        assert!(
            candidate["matching_skills"][0]["key"].is_string(),
            "{candidate}"
        );
        assert!(candidate["citizen"].is_boolean() && candidate["resident"].is_boolean());
    }
    let by_name = call(
        "find_candidates",
        serde_json::json!({"sort_by": "willpower", "limit": 2}),
    )
    .await;
    assert!(by_name.get("error").is_none(), "{by_name}");
    let bad = call(
        "find_candidates",
        serde_json::json!({"attribute": "charisma"}),
    )
    .await;
    assert!(bad.get("error").is_some(), "{bad}");
    let urgent = call("get_next_urgent_announcements", serde_json::json!({})).await;
    assert!(urgent.get("error").is_none(), "{urgent}");
    assert!(
        urgent["reports"].as_array().unwrap().len() <= 10,
        "{urgent}"
    );
    let urgent_ids: Vec<i64> = urgent["reports"]
        .as_array()
        .unwrap()
        .iter()
        .map(|report| report["id"].as_i64().unwrap())
        .collect();
    assert!(
        urgent_ids.windows(2).all(|window| window[0] < window[1]),
        "{urgent}"
    );
    assert!(urgent["has_more"].is_boolean(), "{urgent}");
    let invalid_next_args = call(
        "get_next_urgent_announcements",
        serde_json::json!({"limit": 5}),
    )
    .await;
    assert!(
        invalid_next_args.get("error").is_some(),
        "{invalid_next_args}"
    );

    let mundane = call("get_next_mundane_announcements", serde_json::json!({})).await;
    assert!(mundane.get("error").is_none(), "{mundane}");
    assert!(
        mundane["reports"]
            .as_array()
            .unwrap()
            .windows(2)
            .all(|window| {
                window[0]["id"].as_i64().unwrap() < window[1]["id"].as_i64().unwrap()
            }),
        "{mundane}"
    );

    let reports = call("get_recent_announcements", serde_json::json!({"limit": 5})).await;
    assert!(reports.get("error").is_none(), "{reports}");
    let report_ids: Vec<i64> = reports["reports"]
        .as_array()
        .unwrap()
        .iter()
        .map(|report| report["id"].as_i64().unwrap())
        .collect();
    assert!(
        report_ids.windows(2).all(|window| window[0] > window[1]),
        "{reports}"
    );
    assert_eq!(reports["latest_id"].as_i64(), report_ids.first().copied());
    assert_eq!(reports["oldest_id"].as_i64(), report_ids.last().copied());

    let date = overview["game_date"].as_str().expect("game_date string");
    let today = &date[..date.rfind(':').unwrap()];
    let ranged = call(
        "get_recent_announcements",
        serde_json::json!({"from": "000-01-01", "to": today}),
    )
    .await;
    assert!(ranged.get("error").is_none(), "{ranged}");
    let none = call(
        "get_recent_announcements",
        serde_json::json!({"from": "9999-01-01"}),
    )
    .await;
    assert_eq!(none["total_matching"], 0, "{none}");
    let bad = call(
        "get_recent_announcements",
        serde_json::json!({"from": "nope"}),
    )
    .await;
    assert!(bad.get("error").is_some(), "{bad}");
    let deaths = call(
        "get_recent_announcements",
        serde_json::json!({"category": "death", "limit": 50}),
    )
    .await;
    assert!(deaths.get("error").is_none(), "{deaths}");
    assert!(
        deaths["reports"]
            .as_array()
            .unwrap()
            .iter()
            .all(|r| r["category"] == "death"),
        "{deaths}"
    );
    let bad = call(
        "get_recent_announcements",
        serde_json::json!({"category": "nope"}),
    )
    .await;
    assert!(bad.get("error").is_some(), "{bad}");
    if let Some(oldest_id) = reports["oldest_id"].as_i64() {
        let older = call(
            "get_recent_announcements",
            serde_json::json!({"before_id": oldest_id, "limit": 5}),
        )
        .await;
        assert!(older.get("error").is_none(), "{older}");
        assert!(
            older["reports"]
                .as_array()
                .unwrap()
                .iter()
                .all(|report| { report["id"].as_i64().is_some_and(|id| id < oldest_id) }),
            "{older}"
        );
        assert!(
            older["reports"]
                .as_array()
                .unwrap()
                .windows(2)
                .all(|window| {
                    window[0]["id"].as_i64().unwrap() > window[1]["id"].as_i64().unwrap()
                }),
            "{older}"
        );
    }
    let items = call(
        "search_items",
        serde_json::json!({"item_type": "WOOD", "limit": 5}),
    )
    .await;
    assert!(items.get("error").is_none(), "{items}");
    assert!(items["total_matching"].as_u64().unwrap() > 0, "{items}");
    let bad = call("search_items", serde_json::json!({"item_type": "NOPE"})).await;
    assert!(bad.get("error").is_some(), "{bad}");
    let stocks = call("get_food_drink_summary", serde_json::json!({})).await;
    assert!(stocks.get("error").is_none(), "{stocks}");
    assert!(stocks["population"].as_u64().unwrap() > 0, "{stocks}");
    let drinks = call(
        "search_items",
        serde_json::json!({"item_type": "DRINK", "limit": 1}),
    )
    .await;
    assert_eq!(
        stocks["drink"]["total"].as_u64(),
        drinks["quantity_by_type"]["drink"].as_u64().or(Some(0)),
        "{stocks} {drinks}"
    );
    assert!(
        stocks["food"]["available"].as_u64().unwrap() <= stocks["food"]["total"].as_u64().unwrap(),
        "{stocks}"
    );
    let housing = call("get_housing", serde_json::json!({"limit": 5})).await;
    assert!(housing.get("error").is_none(), "{housing}");
    let summary = &housing["summary"];
    assert!(
        summary["free_bed_count"].as_u64().unwrap() <= summary["beds"].as_u64().unwrap(),
        "{housing}"
    );
    assert_eq!(
        housing["total_matching"], summary["free_bed_count"],
        "{housing}"
    );
    assert!(
        housing["free_beds"].as_array().unwrap().len() <= 5 && summary["by_floor"].is_array(),
        "{housing}"
    );
    let unhoused = call(
        "get_housing",
        serde_json::json!({"list": "unhoused", "limit": 5}),
    )
    .await;
    assert_eq!(
        unhoused["total_matching"], unhoused["summary"]["unhoused_count"],
        "{unhoused}"
    );
    let bad_list = call("get_housing", serde_json::json!({"list": "nope"})).await;
    assert!(bad_list.get("error").is_some(), "{bad_list}");
    let zones = call("list_zones", serde_json::json!({"limit": 3})).await;
    assert_eq!(zones["detail"], "summary");
    assert_eq!(zones["zone_types_scope"], "fortress");
    assert!(
        zones["zone_types"].is_array() && zones["zones"].is_array(),
        "{zones}"
    );
    assert!(
        zones["zones"]
            .as_array()
            .unwrap()
            .iter()
            .all(|z| z["type"] != "bedroom"),
        "{zones}"
    );
    if let Some(zone) = zones["zones"].as_array().unwrap().first() {
        let z = zone["position"]["z"].as_i64().unwrap();
        let selected = call(
            "list_zones",
            serde_json::json!({"id": zone["id"], "z": z, "detail": "index"}),
        )
        .await;
        assert_eq!(selected["total_matching"], 1, "{selected}");
        assert_eq!(selected["zones"][0]["id"], zone["id"]);
        assert!(selected["zones"][0].get("area").is_none(), "{selected}");
        assert_eq!(selected["zone_types"], zones["zone_types"]);
        let excluded = call(
            "list_zones",
            serde_json::json!({"id": zone["id"], "z": z + 1}),
        )
        .await;
        assert_eq!(excluded["total_matching"], 0, "{excluded}");
        assert_eq!(excluded["zones"], serde_json::json!([]));
    }
    let locations = call("list_locations", serde_json::json!({})).await;
    assert!(locations["locations"].is_array(), "{locations}");
    assert!(
        locations["locations"]
            .as_array()
            .unwrap()
            .iter()
            .all(|location| location["zone_count"].as_i64().unwrap() > 0),
        "phantom locations must not be returned: {locations}"
    );
    let pig_iron = call(
        "get_reaction",
        serde_json::json!({"code": "PIG_IRON_MAKING", "available_only": false}),
    )
    .await;
    let reactions = pig_iron["reactions"].as_array().unwrap();
    assert_eq!(reactions.len(), 1, "{pig_iron}");
    assert_eq!(reactions[0]["code"], "PIG_IRON_MAKING");
    assert!(reactions[0]["reagents"].is_array(), "{pig_iron}");
    assert!(reactions[0]["products"].is_array(), "{pig_iron}");
    assert!(
        reactions[0]["reagents"]
            .as_array()
            .unwrap()
            .iter()
            .any(|reagent| {
                reagent["material"] == "INORGANIC:IRON"
                    && reagent["required_dimension"] == 150
                    && reagent["quantity_unit"] == "dimension"
            }),
        "{pig_iron}"
    );
    assert!(
        reactions[0]["products"]
            .as_array()
            .unwrap()
            .iter()
            .any(|product| {
                product["material"] == "INORGANIC:PIG_IRON" && product["product_dimension"] == 150
            }),
        "{pig_iron}"
    );
    let searched_reactions = call(
        "get_reaction",
        serde_json::json!({"search": "pig iron", "available_only": false, "limit": 5}),
    )
    .await;
    assert!(
        searched_reactions["reactions"]
            .as_array()
            .unwrap()
            .iter()
            .any(|reaction| reaction["code"] == "PIG_IRON_MAKING"),
        "{searched_reactions}"
    );
    let workshops = call("list_workshops", serde_json::json!({"limit": 50})).await;
    assert!(
        workshops["workshops"]
            .as_array()
            .unwrap()
            .iter()
            .all(|w| w["position"]["x"].is_i64() && w["job_count"].is_u64()),
        "{workshops}"
    );
    let smelters = call(
        "list_workshops",
        serde_json::json!({"name": "Magma Smelter", "limit": 50}),
    )
    .await;
    assert!(
        smelters["workshops"]
            .as_array()
            .unwrap()
            .iter()
            .all(
                |workshop| workshop["stockpile_links"]["take_from_stockpiles"].is_array()
                    && workshop["stockpile_links"]["give_to_stockpiles"].is_array()
            ),
        "{smelters}"
    );
    assert!(
        workshops["workshops"]
            .as_array()
            .unwrap()
            .iter()
            .all(|workshop| workshop["stockpile_links"].is_object()),
        "{workshops}"
    );
    let busy = call(
        "list_workshops",
        serde_json::json!({"only_with_jobs": true, "limit": 50}),
    )
    .await;
    assert!(
        busy["workshops"]
            .as_array()
            .unwrap()
            .iter()
            .all(|w| w["job_count"].as_u64().unwrap() > 0),
        "{busy}"
    );
    // Structured workshop jobs: when a workshop has queued jobs, up to
    // MAX_WORKSHOP_JOBS_LISTED (3) structured records are returned, with
    // native state, worker, flags, and item-delivery progress.
    const WORKSHOP_JOB_STATES: &[&str] = &[
        "suspended",
        "item_lost",
        "unassigned",
        "working",
        "fetching",
        "bringing",
        "assigned",
    ];
    for workshop in busy["workshops"].as_array().unwrap() {
        let job_count = workshop["job_count"].as_u64().unwrap();
        let jobs = workshop["jobs"].as_array().unwrap();
        assert!(
            !jobs.is_empty(),
            "workshop with jobs must list jobs: {workshop}"
        );
        assert!(jobs.len() <= 3, "at most 3 jobs listed: {workshop}");
        assert_eq!(
            workshop["jobs_truncated"],
            serde_json::json!(job_count > jobs.len() as u64),
            "{workshop}"
        );
        for job in jobs {
            assert!(job["id"].is_i64(), "{job}");
            assert!(job["name"].is_string(), "{job}");
            assert!(job["job_type"].is_string(), "{job}");
            assert!(job["state"].is_string(), "{job}");
            assert!(
                WORKSHOP_JOB_STATES.contains(&job["state"].as_str().unwrap()),
                "unexpected job state: {job}"
            );
            assert!(job["wait_reasons"].is_array(), "{job}");
            assert!(
                job["wait_reasons"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .all(|reason| reason.is_string()),
                "{job}"
            );
            assert!(job["flags"].is_array(), "{job}");
            assert!(job["requirements"].is_array(), "{job}");
            assert!(job["item_requirements_count"].is_u64(), "{job}");
            assert!(job["items_requested"].is_i64(), "{job}");
            assert!(job["items_delivered"].is_i64(), "{job}");
            assert!(job["items_remaining"].is_i64(), "{job}");
            assert_eq!(job["quantity_unit"], "dimension", "{job}");
            assert_eq!(job["required_dimension"], job["items_requested"], "{job}");
            let mut requested = 0i64;
            let mut delivered = 0i64;
            for req in job["requirements"].as_array().unwrap() {
                let r = req["requested"].as_i64().unwrap();
                let d = req["delivered"].as_i64().unwrap();
                let rem = req["remaining"].as_i64().unwrap();
                assert_eq!(req["quantity_unit"], "dimension", "{req}");
                assert_eq!(req["required_dimension"], r, "{req}");
                assert_eq!(req["delivered_dimension"], d, "{req}");
                assert_eq!(req["remaining_dimension"], rem, "{req}");
                assert!(r >= 0 && d >= 0 && rem >= 0, "{req}");
                assert!(d <= r, "{req}");
                assert_eq!(rem, r - d, "{req}");
                requested += r;
                delivered += d;
            }
            assert_eq!(job["items_requested"].as_i64().unwrap(), requested, "{job}");
            assert_eq!(job["items_delivered"].as_i64().unwrap(), delivered, "{job}");
            assert_eq!(
                job["items_remaining"].as_i64().unwrap(),
                requested - delivered,
                "{job}"
            );
            if let Some(worker) = job.get("worker") {
                assert!(worker["id"].is_i64(), "{worker}");
                assert!(worker["name"].is_string(), "{worker}");
            }
        }
    }
    let counts = call("get_building_counts", serde_json::json!({})).await;
    assert!(counts["buildings"].is_array(), "{counts}");
    let moods = call("get_strange_moods", serde_json::json!({})).await;
    let squads = call("list_squads", serde_json::json!({"limit": 2})).await;
    assert!(squads["squads"].is_array(), "{squads}");
    let piles = call(
        "list_stockpiles",
        serde_json::json!({"limit": 5, "detail": "full"}),
    )
    .await;
    assert!(piles["stockpiles"].is_array(), "{piles}");
    assert!(
        piles["stockpiles"]
            .as_array()
            .unwrap()
            .iter()
            .all(|pile| pile["links_only"].is_boolean()
                && pile["stockpile_links"].is_object()
                && pile["subfilters"].is_object()),
        "{piles}"
    );
    let coke = call(
        "list_stockpiles",
        serde_json::json!({"name": "Coke bars", "limit": 5, "detail": "full"}),
    )
    .await;
    let coke_piles = coke["stockpiles"].as_array().unwrap();
    for pile in coke_piles {
        let accepts = pile["accepts"].as_array().unwrap();
        if accepts.iter().any(|category| category == "bars_blocks") {
            assert!(pile["subfilters"]["bars_blocks"].is_object(), "{pile}");
        }
        for (pile_direction, workshop_direction) in [
            ("give_to_workshops", "take_from_stockpiles"),
            ("take_from_workshops", "give_to_stockpiles"),
        ] {
            let links = pile["stockpile_links"][pile_direction].as_array().unwrap();
            for workshop in smelters["workshops"].as_array().unwrap() {
                if links.iter().any(|link| link["id"] == workshop["id"]) {
                    assert!(
                        workshop["stockpile_links"][workshop_direction]
                            .as_array()
                            .unwrap()
                            .iter()
                            .any(|link| link["id"] == pile["id"]),
                        "inconsistent links: {pile} {workshop}"
                    );
                }
            }
        }
    }
    assert!(moods["moods"].is_array(), "{moods}");
    let automation = call("get_dfhack_automation", serde_json::json!({})).await;
    assert!(automation["enabled"].is_array(), "{automation}");
}

/// Item search and stock summaries must not disclose stock on unrevealed tiles.
#[tokio::test]
#[ignore = "requires a running game"]
async fn hidden_items_are_not_reported() {
    use dfcompanion::ai_tools::execute_named;

    reload_lua_module();
    let history = NotificationHistory::new();
    let session_id = dfcompanion::game_state::GameState::new(
        Notifier::new(NotificationHistory::new()),
        tokio::sync::watch::channel(dfcompanion::game_state::LifecycleStatus::default()).1,
    )
    .query_lifecycle()
    .expect("Could not query the fortress")
    .session_id
    .expect("No fortress session is loaded");
    let lifecycle = tokio::sync::watch::channel(dfcompanion::game_state::LifecycleStatus {
        state: dfcompanion::game_state::LifecycleState::MapLoaded,
        fortress_name: None,
        session_id: Some(session_id),
        fortress_persona_id: None,
    })
    .1;
    let game_state = dfcompanion::game_state::GameState::new(Notifier::new(history), lifecycle);
    let call = |name: &'static str, args: serde_json::Value| {
        let game_state = game_state.clone();
        async move {
            let text = execute_named(&game_state, name, args).await;
            serde_json::from_str::<serde_json::Value>(&text).unwrap()
        }
    };

    let items = call(
        "search_items",
        serde_json::json!({"item_type": "THREAD", "limit": 50}),
    )
    .await;
    assert!(items.get("error").is_none(), "{items}");
    for item in items["items"].as_array().unwrap_or(&Vec::new()) {
        for location in item["locations"].as_array().unwrap_or(&Vec::new()) {
            let tile = call(
                "inspect_tile",
                serde_json::json!({
                    "x": location["x"],
                    "y": location["y"],
                    "z": location["z"],
                }),
            )
            .await;
            assert_ne!(
                tile["hidden"], true,
                "{item} at hidden location {location}: {tile}"
            );
        }
    }

    let stocks = call("get_food_drink_summary", serde_json::json!({})).await;
    assert!(stocks.get("error").is_none(), "{stocks}");
}

#[test]
#[ignore = "requires a running game"]
fn internal_lua_modules_are_not_rpc_visible() {
    let mut client = connect();
    for module in [
        "internal.dfcompanion.common",
        "rpc.internal.dfcompanion.common",
    ] {
        let result = client.core().run_lua(dfhack_remote::CoreRunLuaRequest {
            module: module.to_owned(),
            function: "reply".to_owned(),
            arguments: vec!["{}".to_owned()],
        });
        assert!(
            result.is_err(),
            "internal module {module} must not be a valid RunLua target"
        );
    }
}

fn whole_map_request() -> BlockRequest {
    BlockRequest {
        min_x: Some(0),
        max_x: Some(10_000),
        min_y: Some(0),
        max_y: Some(10_000),
        min_z: Some(0),
        max_z: Some(1_000),
        ..Default::default()
    }
}

#[test]
#[ignore = "requires a running game"]
fn raw_creature_raws_utf8() {
    let found = scan(
        "GetCreatureRaws",
        dfhack_remote::CreatureRawList::full_name(),
        Vec::new(),
    );
    assert_eq!(found, 0, "non-UTF-8 strings found");
}

#[test]
#[ignore = "requires a running game"]
fn raw_unit_list_utf8() {
    let found = scan(
        "GetUnitList",
        dfhack_remote::UnitList::full_name(),
        Vec::new(),
    );
    assert_eq!(found, 0, "non-UTF-8 strings found");
}

#[test]
#[ignore = "requires a running game"]
fn raw_unit_list_inside_utf8() {
    let found = scan(
        "GetUnitListInside",
        dfhack_remote::UnitList::full_name(),
        whole_map_request().encode_to_vec(),
    );
    assert_eq!(found, 0, "non-UTF-8 strings found");
}

#[test]
#[ignore = "requires a running game"]
fn raw_material_and_item_lists_utf8() {
    let material = dfhack_remote::MaterialList::full_name();
    let mut found = 0;
    for method in ["GetMaterialList", "GetGrowthList", "GetItemList"] {
        found += scan(method, material.clone(), Vec::new());
    }
    found += scan(
        "GetPlantRaws",
        dfhack_remote::PlantRawList::full_name(),
        Vec::new(),
    );
    assert_eq!(found, 0, "non-UTF-8 strings found");
}

/// Calls a RemoteFortressReader method without decoding the reply and prints
/// every string-like field that is not valid UTF-8. Returns how many were found.
fn scan(method: &str, output_msg: String, request: Vec<u8>) -> usize {
    let input_msg = if request.is_empty() {
        EmptyMessage::full_name()
    } else {
        BlockRequest::full_name()
    };
    let mut raw = RawClient::connect();
    let reply = raw
        .call(
            "RemoteFortressReader",
            method,
            &input_msg,
            &output_msg,
            &request,
        )
        .unwrap_or_else(|error| panic!("{method} failed: {error}"));
    let mut findings = Vec::new();
    let well_formed = scan_message(&reply, "", &mut findings);
    println!(
        "{method}: {} bytes, well-formed protobuf: {well_formed}, {} non-UTF-8 string(s)",
        reply.len(),
        findings.len()
    );
    let total = findings.len();
    let mut by_path = BTreeMap::<String, (usize, Vec<u8>)>::new();
    for (path, bytes) in findings {
        by_path.entry(generalize(&path)).or_insert((0, bytes)).0 += 1;
    }
    for (path, (count, example)) in &by_path {
        println!(
            "  field {path}: {count} occurrence(s); example bytes \"{}\" => lossy \"{}\"",
            example.escape_ascii(),
            String::from_utf8_lossy(example)
        );
    }
    total
}

/// "1[12].8[3].20" -> "1.8.20", so occurrences are grouped by field.
fn generalize(path: &str) -> String {
    let mut out = String::new();
    let mut in_index = false;
    for c in path.chars() {
        match c {
            '[' => in_index = true,
            ']' => in_index = false,
            _ if !in_index => out.push(c),
            _ => {}
        }
    }
    out
}

struct RawClient {
    stream: TcpStream,
    bound: BTreeMap<String, i16>,
}

impl RawClient {
    fn connect() -> Self {
        let port = std::env::var("DFHACK_PORT").unwrap_or_else(|_| "5000".to_owned());
        let mut stream = TcpStream::connect(format!("127.0.0.1:{port}"))
            .unwrap_or_else(|error| panic!("Could not connect to DFHack: {error}"));
        stream.write_all(b"DFHack?\n").unwrap();
        stream.write_all(&1i32.to_le_bytes()).unwrap();
        let mut reply = [0u8; 12];
        stream.read_exact(&mut reply).unwrap();
        assert_eq!(&reply[..8], b"DFHack!\n", "unexpected handshake reply");
        Self {
            stream,
            bound: BTreeMap::new(),
        }
    }

    fn call(
        &mut self,
        plugin: &str,
        method: &str,
        input_msg: &str,
        output_msg: &str,
        request: &[u8],
    ) -> Result<Vec<u8>, String> {
        let key = format!("{plugin}:{method}");
        let id = match self.bound.get(&key) {
            Some(id) => *id,
            None => {
                let bind = dfhack_remote::CoreBindRequest {
                    method: method.to_owned(),
                    input_msg: input_msg.to_owned(),
                    output_msg: output_msg.to_owned(),
                    plugin: Some(plugin.to_owned()),
                };
                let reply = self
                    .round_trip(0, &bind.encode_to_vec())
                    .map_err(|error| format!("could not bind {key}: {error}"))?;
                let reply = dfhack_remote::CoreBindReply::decode(reply.as_slice())
                    .map_err(|error| error.to_string())?;
                let id = reply.assigned_id as i16;
                self.bound.insert(key, id);
                id
            }
        };
        self.round_trip(id, request)
    }

    fn round_trip(&mut self, id: i16, payload: &[u8]) -> Result<Vec<u8>, String> {
        let io = |error: std::io::Error| error.to_string();
        let mut header = Vec::with_capacity(8);
        header.extend_from_slice(&id.to_le_bytes());
        header.extend_from_slice(&0i16.to_le_bytes());
        header.extend_from_slice(&(payload.len() as i32).to_le_bytes());
        self.stream.write_all(&header).map_err(io)?;
        self.stream.write_all(payload).map_err(io)?;
        loop {
            let mut header = [0u8; 8];
            self.stream.read_exact(&mut header).map_err(io)?;
            let code = i16::from_le_bytes([header[0], header[1]]);
            let size = i32::from_le_bytes([header[4], header[5], header[6], header[7]]);
            if code == -2 {
                return Err(format!("RPC failure, command result {size}"));
            }
            let mut body = vec![0u8; size.max(0) as usize];
            self.stream.read_exact(&mut body).map_err(io)?;
            match code {
                -1 => return Ok(body),
                -3 => continue,
                other => return Err(format!("unexpected reply code {other}")),
            }
        }
    }
}

impl Drop for RawClient {
    fn drop(&mut self) {
        let mut header = Vec::with_capacity(8);
        header.extend_from_slice(&(-4i16).to_le_bytes());
        header.extend_from_slice(&0i16.to_le_bytes());
        header.extend_from_slice(&0i32.to_le_bytes());
        let _ = self.stream.write_all(&header);
    }
}

fn read_varint(buf: &[u8], pos: &mut usize) -> Option<u64> {
    let mut value = 0u64;
    for shift in (0..70).step_by(7) {
        let byte = *buf.get(*pos)?;
        *pos += 1;
        value |= u64::from(byte & 0x7f).checked_shl(shift).unwrap_or(0);
        if byte & 0x80 == 0 {
            return Some(value);
        }
    }
    None
}

/// A decoded protobuf field: its number and, for length-delimited fields, its
/// payload.
type ProtoField<'a> = (u64, Option<&'a [u8]>);

/// Strictly splits a buffer into (field number, length-delimited payload) pairs.
/// Returns None if it is not a well-formed protobuf message.
fn parse_fields(buf: &[u8]) -> Option<Vec<ProtoField<'_>>> {
    let mut fields = Vec::new();
    let mut pos = 0;
    while pos < buf.len() {
        let tag = read_varint(buf, &mut pos)?;
        let number = tag >> 3;
        if number == 0 {
            return None;
        }
        match tag & 7 {
            0 => {
                read_varint(buf, &mut pos)?;
                fields.push((number, None));
            }
            1 => {
                pos = pos.checked_add(8).filter(|&end| end <= buf.len())?;
                fields.push((number, None));
            }
            5 => {
                pos = pos.checked_add(4).filter(|&end| end <= buf.len())?;
                fields.push((number, None));
            }
            2 => {
                let len = usize::try_from(read_varint(buf, &mut pos)?).ok()?;
                let end = pos.checked_add(len).filter(|&end| end <= buf.len())?;
                fields.push((number, Some(&buf[pos..end])));
                pos = end;
            }
            _ => return None,
        }
    }
    Some(fields)
}

/// Heuristically decides, per length-delimited field, whether it is a nested
/// message or a string. Text that is valid UTF-8 without control characters is
/// a string; anything else that parses as a message is recursed into; the rest
/// is a string, and reported if it is not valid UTF-8.
fn scan_message(buf: &[u8], path: &str, findings: &mut Vec<(String, Vec<u8>)>) -> bool {
    let Some(fields) = parse_fields(buf) else {
        return false;
    };
    let mut counts = BTreeMap::<u64, usize>::new();
    for (number, payload) in fields {
        let index = counts.entry(number).or_default();
        let field_path = if path.is_empty() {
            format!("{number}[{index}]")
        } else {
            format!("{path}.{number}[{index}]")
        };
        *index += 1;
        let Some(payload) = payload else { continue };
        let clean_text = std::str::from_utf8(payload)
            .map(|text| !text.chars().any(char::is_control))
            .unwrap_or(false);
        if clean_text || payload.is_empty() {
            continue;
        }
        if !scan_message(payload, &field_path, findings) && std::str::from_utf8(payload).is_err() {
            findings.push((field_path, payload.to_vec()));
        }
    }
    true
}

#[test]
fn wire_scanner_finds_invalid_utf8_strings() {
    // field 1 = message { field 2 = "ok", field 3 = [0x82, 0x83] }
    let inner = [&[0x12, 2][..], b"ok", &[0x1a, 2, 0x82, 0x83]].concat();
    let outer = [&[0x0a, inner.len() as u8][..], &inner].concat();
    let mut findings = Vec::new();
    assert!(scan_message(&outer, "", &mut findings));
    assert_eq!(findings, vec![("1[0].3[0]".to_owned(), vec![0x82, 0x83])]);
    assert_eq!(generalize("1[12].8[3].20"), "1.8.20");
}
