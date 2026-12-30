--@ module = true

-- Thin RunLua-facing facade. Domain implementation lives in rpc/dfcompanion/
-- modules so callers continue to use the stable rpc.dfcompanion module name.
local modules = {
    lifecycle = reqscript('internal/dfcompanion/lifecycle'),
    creatures = reqscript('internal/dfcompanion/creatures'),
    work = reqscript('internal/dfcompanion/work'),
    reports = reqscript('internal/dfcompanion/reports'),
    items = reqscript('internal/dfcompanion/items'),
    places = reqscript('internal/dfcompanion/places'),
    squads = reqscript('internal/dfcompanion/squads'),
    moods = reqscript('internal/dfcompanion/moods'),
    automation = reqscript('internal/dfcompanion/automation'),
    tile = reqscript('internal/dfcompanion/tile'),
    common = reqscript('internal/dfcompanion/common'),
}

function guarded(f)
    return function(expected_session, ...)
        modules.lifecycle.require_session(expected_session)
        return f(...)
    end
end

function lifecycle_state_read_only()
    return modules.lifecycle.lifecycle_state(true)
end

-- Re-export module functions, most with session guards applied via `guarded`
budget_directory = modules.lifecycle.budget_directory
building_counts = guarded(modules.places.building_counts)
check_session = modules.lifecycle.check_session
dfhack_automation = guarded(modules.automation.dfhack_automation)
diagnose_production_block = guarded(modules.places.diagnose_production_block)
find_candidates = guarded(modules.creatures.find_candidates)
food_drink_summary = guarded(modules.items.food_drink_summary)
game_date = modules.lifecycle.game_date
geometry_overview = guarded(modules.places.geometry_overview)
geometry_places = guarded(modules.places.geometry_places)
get_reaction = guarded(modules.work.list_reactions)
housing = guarded(modules.places.housing)
inspect_tile = guarded(modules.tile.inspect_tile)
known_creatures = guarded(modules.creatures.known_creatures)
labor_coverage = guarded(modules.work.labor_coverage)
lifecycle_state = modules.lifecycle.lifecycle_state
list_deities = guarded(modules.creatures.list_deities)
list_locations = guarded(modules.places.list_locations)
list_squads = guarded(modules.squads.list_squads)
list_stockpiles = guarded(modules.places.list_stockpiles)
list_work_details = guarded(modules.work.list_work_details)
list_work_orders = guarded(modules.work.list_work_orders)
list_workshops = guarded(modules.places.list_workshops)
list_zones = guarded(modules.places.list_zones)
load_chat_state = modules.lifecycle.load_chat_state
mind_of = guarded(modules.creatures.mind_of)
next_mundane_announcements = guarded(modules.reports.next_mundane_announcements)
next_urgent_announcements = guarded(modules.reports.next_urgent_announcements)
pause_for_ai_block = guarded(modules.lifecycle.pause_for_ai_block)
recent_announcements = guarded(modules.reports.recent_announcements)
save_chat_state = modules.lifecycle.save_chat_state
search_items = guarded(modules.items.search_items)
strange_moods = guarded(modules.moods.strange_moods)
z_offset = modules.common.z_offset

-- The bridge registers its session lifecycle callback when DFHack loads the
-- mod's `dfcompanion.lua` at startup or world load. Lifecycle queries must not
-- re-run that script: doing so reads the installed files on every poll and
-- fails if the mod directory was removed while the game kept running.

local function poll_signals_impl(expected_session, since_id, read_only)
    modules.lifecycle.require_session(expected_session)
    local result = modules.reports.poll_urgent_announcements(since_id)
    local state = modules.lifecycle.load_settings(expected_session, read_only).checkin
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

function poll_signals(expected_session, since_id)
    return poll_signals_impl(expected_session, since_id, false)
end

function poll_signals_read_only(expected_session, since_id)
    return poll_signals_impl(expected_session, since_id, true)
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

-- Bridge runtime identity.
--
-- The Companion ships this file and also talks to whatever copy of it DFHack
-- currently has loaded. Those are not necessarily the same thing: after the
-- Companion installs an update, the copy executing inside a running game stays
-- the old one until DFHack reloads it at the next world load or Dwarf Fortress
-- is restarted.
--
-- Bump BRIDGE_PROTOCOL_VERSION whenever the set of functions, argument shapes,
-- or return shapes that the Companion depends on changes incompatibly; the
-- Companion refuses to use a bridge whose protocol version it does not expect.

local BRIDGE_PROTOCOL_VERSION = 2

local function strip_source_prefix(source)
    if type(source) ~= 'string' or source == '' then return '' end
    if source:sub(1, 1) == '@' or source:sub(1, 1) == '=' then
        return source:sub(2)
    end
    return source
end

local function mod_root_from_source(path)
    if type(path) ~= 'string' or path == '' then return nil end
    return path:match('^(.*)[\\/]scripts_modinstalled[\\/]internal[\\/]dfcompanion[\\/][^\\/]*$')
end

local function read_file(path)
    local ok, file = pcall(io.open, path, 'r')
    if not ok or not file then return nil end
    local contents = file:read('*a')
    file:close()
    return type(contents) == 'string' and contents or nil
end

local loaded_path = ''
do
    local ok, info = pcall(function() return debug.getinfo(1, 'S') end)
    if ok and type(info) == 'table' then
        loaded_path = strip_source_prefix(info.source)
    end
end
local loaded_root = mod_root_from_source(loaded_path)
local loaded_set_hash = nil
if loaded_root then
    local metadata = read_file(loaded_root .. '/data/dfcompanion-install.yaml')
    if metadata then
        loaded_set_hash = metadata:match('bundled_set_hash:%s*([0-9a-fA-F]+)')
    end
end

-- Reads the distributed version of the mod whose files provided this module,
-- or nil when the layout is not the expected one.
local function mod_version_from_source(root)
    if not root then return nil end
    local contents = read_file(root .. '/info.txt')
    if not contents then return nil end
    return contents:match('%[DISPLAYED_VERSION:([^%]]+)%]')
end

-- Reports which bridge implementation is executing, so the Companion can
-- compare it with the copy it shipped. `loaded_set_hash` is the installation
-- record read when this module was loaded: after an update the file on disk
-- carries a new hash while the running game still holds the old one, which is
-- how a pending restart is detected even across Companion restarts. Never
-- raises: callers treat a failure to answer as "the bridge is not usable".
function bridge_info()
    -- DFHack exposes onStateChange as a proxy object -- userdata with
    -- metamethods, not a table -- so type() cannot classify it and the
    -- registration must be looked up directly. The lookup itself may raise if
    -- the proxy rejects the key, so any failure means "not registered".
    local ok, callback = pcall(function()
        return dfhack.onStateChange.dfcompanion_lifecycle
    end)
    if not ok then callback = nil end
    return require('json').encode({
        protocol_version = BRIDGE_PROTOCOL_VERSION,
        module_path = loaded_path,
        lifecycle_registered = type(callback) == 'function',
        mod_version = mod_version_from_source(loaded_root),
        loaded_set_hash = loaded_set_hash,
    }, {pretty = false})
end
