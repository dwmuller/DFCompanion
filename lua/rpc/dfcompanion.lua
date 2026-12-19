local _ENV = mkmodule('rpc.dfcompanion')

-- Thin RunLua-facing facade. Domain implementation lives in rpc/dfcompanion/
-- modules so callers continue to use the stable rpc.dfcompanion module name.
local modules = {
    lifecycle = require('dfcompanion.internal.lifecycle'),
    creatures = require('dfcompanion.internal.creatures'),
    work = require('dfcompanion.internal.work'),
    reports = require('dfcompanion.internal.reports'),
    items = require('dfcompanion.internal.items'),
    places = require('dfcompanion.internal.places'),
    squads = require('dfcompanion.internal.squads'),
    moods = require('dfcompanion.internal.moods'),
    automation = require('dfcompanion.internal.automation'),
    tile = require('dfcompanion.internal.tile'),
}

local exports = {
    pause_for_ai_block = modules.lifecycle,
    check_session = modules.lifecycle,
    take_ai_block_pause_reason = modules.lifecycle,
    z_offset = modules.lifecycle,
    game_date = modules.lifecycle,
    fortress_name = modules.lifecycle,
    load_chat_state = modules.lifecycle,
    save_chat_state = modules.lifecycle,
    lifecycle_state = modules.lifecycle,
    known_creatures = modules.creatures,
    find_candidates = modules.creatures,
    mind_of = modules.creatures,
    list_work_details = modules.work,
    labor_coverage = modules.work,
    list_work_orders = modules.work,
    get_reaction = modules.work,
    report_entry = modules.reports,
    recent_reports = modules.reports,
    next_urgent_announcements = modules.reports,
    next_mundane_announcements = modules.reports,
    recent_announcements = modules.reports,
    search_items = modules.items,
    food_drink_summary = modules.items,
    housing = modules.places,
    list_zones = modules.places,
    list_locations = modules.places,
    list_workshops = modules.places,
    diagnose_production_block = modules.places,
    building_counts = modules.places,
    geometry_overview = modules.places,
    geometry_places = modules.places,
    list_stockpiles = modules.places,
    list_squads = modules.squads,
    strange_moods = modules.moods,
    dfhack_automation = modules.automation,
    inspect_tile = modules.tile,
}

-- Every export takes the expected fortress session as its first argument and
-- fails if it is no longer current, unless it is listed here. New exports are
-- therefore guarded by default.
local session_exempt = {
    -- Session bootstrap: DFC learns the session from this call.
    lifecycle_state = true,
    -- These check the session themselves.
    load_chat_state = true,
    save_chat_state = true,
    -- Used in-process by the plugin, not by DFC over RPC.
    game_date = true,
    fortress_name = true,
    z_offset = true,
    report_entry = true,
    take_ai_block_pause_reason = true,
}

for name, module in pairs(exports) do
    local implementation = module[name]
    if implementation == nil then
        error('Missing rpc.dfcompanion export: ' .. name)
    end
    if not session_exempt[name] then
        local unguarded = implementation
        implementation = function(expected_session, ...)
            modules.lifecycle.require_session(expected_session)
            return unguarded(...)
        end
    end
    _ENV[name] = implementation
end

-- Load the bridge so its session lifecycle callback is registered.
function lifecycle_state()
    reqscript('dfcompanion')
    return modules.lifecycle.lifecycle_state()
end

function latest_urgent_announcement_id(expected_session)
    modules.lifecycle.require_session(expected_session)
    return modules.reports.latest_urgent_announcement_id()
end

function poll_signals(expected_session, since_id)
    modules.lifecycle.require_session(expected_session)
    local result = modules.reports.poll_urgent_announcements(since_id)
    local state = modules.lifecycle.load_settings(expected_session).checkin
    result.game_tick = df.global.cur_year * 403200 + df.global.cur_year_tick
    result.game_date = modules.lifecycle.game_date()
    result.paused = df.global.pause_state
    result.checkin = {
        interval = state.interval,
        revision = state.revision,
        next_due = state.next_due,
        pending_tick = state.pending_tick,
        pending_date = state.pending_date,
    }
    return require('json').encode(result, {pretty = false})
end

function advance_checkin(expected_session, revision, previous_due, previous_pending, next_due)
    modules.lifecycle.require_session(expected_session)
    revision, previous_due, next_due = tonumber(revision), tonumber(previous_due), tonumber(next_due)
    if previous_pending == '' then
        previous_pending = nil
    else
        previous_pending = tonumber(previous_pending)
        if not previous_pending or previous_pending < 0 or previous_pending % 1 ~= 0 then
            error('Invalid pending check-in.')
        end
    end
    if not revision or not previous_due or not next_due
        or revision < 0 or revision % 1 ~= 0 or previous_due < 0 or previous_due % 1 ~= 0
        or next_due < previous_due or next_due % 1 ~= 0 then
        error('Invalid check-in deadline update.')
    end
    local state = modules.lifecycle.load_settings(expected_session).checkin
    if state.revision ~= revision or not state.interval or state.next_due ~= previous_due
        or state.pending_tick ~= previous_pending then
        error('Check-in settings or deadline changed.')
    end
    state.next_due = next_due
    state.pending_tick = nil
    state.pending_date = nil
    modules.lifecycle.save_settings(expected_session, nil, state)
    return 'true'
end

function load_settings(expected_session)
    modules.lifecycle.require_session(expected_session)
    return require('json').encode(modules.lifecycle.load_settings(expected_session), {pretty = false})
end

local function encode_checkin(state)
    return require('json').encode({interval = state.interval, revision = state.revision,
        event_turns = state.event_turns == true, event_revision = state.event_revision or 0},
        {pretty = false})
end

local function set_interval(state, interval)
    if state.interval == interval then return end
    if state.revision >= 2147483647 then error('Check-in revision exhausted.') end
    state.revision = state.revision + 1
    state.interval = interval
    state.next_due = interval and (df.global.cur_year * 403200 + df.global.cur_year_tick + interval) or nil
    state.pending_date = nil
    state.pending_tick = nil
end

local function set_event_turns(state, enabled)
    if (state.event_turns == true) == enabled then return end
    if (state.event_revision or 0) >= 2147483647 then
        error('Announcement setting revision exhausted.')
    end
    state.event_turns = enabled
    state.event_revision = (state.event_revision or 0) + 1
end

function save_settings(expected_session, persona_id, event_turns, periodic_turns)
    modules.lifecycle.require_session(expected_session)
    if event_turns ~= nil or periodic_turns ~= nil then
        if type(persona_id) ~= 'string'
            or (event_turns ~= 'true' and event_turns ~= 'false')
            or (periodic_turns ~= 'true' and periodic_turns ~= 'false') then
            error('Invalid fortress settings.')
        end
        local state = modules.lifecycle.load_settings(expected_session).checkin
        set_event_turns(state, event_turns == 'true')
        set_interval(state, periodic_turns == 'true' and (state.interval or 1200) or nil)
        modules.lifecycle.save_settings(expected_session, persona_id, state)
        return encode_checkin(state)
    end
    return modules.lifecycle.save_settings(expected_session, persona_id)
end

function set_checkin_interval(expected_session, interval)
    modules.lifecycle.require_session(expected_session)
    if interval == '' then
        interval = nil
    else
        interval = tonumber(interval)
        if not interval or interval < 1 or interval % 1 ~= 0 or interval > 2147483647 then
            error('Check-in interval must be a positive number of game ticks.')
        end
    end
    local state = modules.lifecycle.load_settings(expected_session).checkin
    if state.interval ~= interval then
        set_interval(state, interval)
        modules.lifecycle.save_settings(expected_session, nil, state)
    end
    return encode_checkin(state)
end

function set_checkin_event_turns(expected_session, enabled)
    modules.lifecycle.require_session(expected_session)
    if enabled ~= 'true' and enabled ~= 'false' then error('Invalid urgent announcement setting.') end
    local state = modules.lifecycle.load_settings(expected_session).checkin
    local was_enabled = state.event_turns == true
    set_event_turns(state, enabled == 'true')
    if was_enabled ~= (enabled == 'true') then
        modules.lifecycle.save_settings(expected_session, nil, state)
    end
    return encode_checkin(state)
end

return _ENV
