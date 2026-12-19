local root, installed_root = ...
assert(root)
local lifecycle_path = installed_root
    and installed_root .. '\\hack\\lua\\dfcompanion\\internal\\lifecycle.lua'
    or root .. '\\lua\\dfcompanion\\internal\\lifecycle.lua'
local plugin_path = installed_root
    and installed_root .. '\\hack\\scripts\\dfcompanion.lua'
    or root .. '\\lua\\plugin\\dfcompanion.lua'
local json = require('json')
local saved = {}
local site = 1
local loaded = true
local now, frames = 0, 0
local timers = {}
local random = 0
local status_reports = {}
local status_by_id = {}
local game = {cur_year = 250, cur_year_tick = 50, world = {status = {reports = status_reports}}}
local available = true
local fail_ticks = false
local fail_save = false
local writes = 0
local sent = {}
local sent_urgent = {}
local errors = {}
local paused = false
local latest_urgent = ''

local fake = {
    gui = {makeAnnouncement = function(_, flags, _, text)
        assert(flags.D_DISPLAY and flags.ALERT)
        local index = #status_by_id
        local report = {id = 100 + index, text = text, status = true,
            flags = {announcement = true}, urgent = true}
        status_reports[index] = report
        table.insert(status_by_id, report)
        return index
    end},
    random = {new = function()
        return {random = function() random = random + 1; return random end}
    end},
    world = {
        isFortressMode = function() return loaded end,
        getCurrentSite = function() return {id = site, name = {}} end,
        SetPauseState = function(value) paused = value end,
    },
    isMapLoaded = function() return loaded end,
    isWorldLoaded = function() return loaded end,
    isSiteLoaded = function() return loaded end,
    translation = {translateName = function() return 'Test fortress' end},
    persistent = {
        getSiteDataString = function(key) return saved[site] and saved[site][key] end,
        saveSiteData = function(key, state)
            if fail_save then error('simulated persistence failure') end
            saved[site] = saved[site] or {}
            saved[site][key] = json.encode(state, {pretty = false})
            writes = writes + 1
        end,
        deleteSiteData = function(key)
            if saved[site] then saved[site][key] = nil end
        end,
    },
    timeout = function(delay, mode, callback)
        if mode == 'ticks' and fail_ticks then return nil end
        local id = #timers + 1
        timers[id] = {mode = mode, due = (mode == 'ticks' and now or frames) + delay,
            callback = callback}
        return id
    end,
    timeout_active = function(id, callback)
        if timers[id] then timers[id].callback = callback end
    end,
    getOSType = function() return 'windows' end,
    onStateChange = {},
    printerr = function(message) table.insert(errors, message) end,
}

local function load_with_env(path, env)
    setmetatable(env, {__index = _G})
    return assert(loadfile(path, 't', env))()
end

local lifecycle = load_with_env(lifecycle_path, {
    dfhack = fake,
    require = function(name)
        assert(name == 'dfcompanion.internal.common')
        return {json = json, format_date = function(year, tick)
            return ('%d-01-01:%d'):format(year, tick)
        end}
    end,
})

local socket = {tcp = {connect = function()
    if not available then error('service unavailable') end
    local response
    return {
        setTimeout = function() end,
        setBlocking = function() end,
        send = function(_, request)
            local session = assert(request:match('\r\nx%-dfcompanion%-session: ([^\r]+)'))
            local body = '{"status":"accepted"}'
            response = {'HTTP/1.1 200 OK', 'x-dfcompanion-session: ' .. session,
                'Content-Length: ' .. #body, '', body}
            if request:find('/api/plugin/checkin', 1, true) then
                local event = json.decode(assert(request:match('\r\n\r\n(.*)$')))
                table.insert(sent, event)
            elseif request:find('/api/plugin/urgent-announcement', 1, true) then
                local event = json.decode(assert(request:match('\r\n\r\n(.*)$')))
                table.insert(sent_urgent, event)
            end
        end,
        receive = function(_, mode)
            if mode == '*l' then return table.remove(response, 1) end
            local byte = response[1]:sub(1, 1)
            response[1] = response[1]:sub(2)
            return byte
        end,
        close = function() end,
    }
end}}
local eventful = {eventType = {REPORT = 1}, onReport = {}, enableEvent = function() end}
local env = {
    dfhack = fake,
    df = {global = game, announcement_type = {REACHED_PEAK = 0},
        announcement_flags = {new = function() return {delete = function() end} end},
        report = {find = function(id)
            for _, report in ipairs(status_by_id) do
                if report.id == id then return report end
            end
            return {flags = {announcement = id ~= 8}, urgent = id ~= 7, text = 'report'}
        end}},
    dfhack_flags = {module = true},
    SC_MAP_LOADED = 1, SC_MAP_UNLOADED = 2,
    SC_WORLD_LOADED = 3, SC_WORLD_UNLOADED = 4,
    SC_PAUSED = 5, SC_UNPAUSED = 6,
    require = function(name)
        if name == 'json' then return json end
        if name == 'plugins.luasocket' then return socket end
        if name == 'plugins.eventful' then return eventful end
        if name == 'rpc.dfcompanion' then
            return {game_date = function()
                local month = math.floor(game.cur_year_tick / 33600) + 1
                local day = math.floor(game.cur_year_tick / 1200) % 28 + 1
                return ('%d-%02d-%02d:%d'):format(
                    game.cur_year, month, day, game.cur_year_tick % 1200)
            end}
        end
        if name == 'dfcompanion.internal.lifecycle' then return lifecycle end
        if name == 'dfcompanion.internal.reports' then
            return {is_urgent_announcement = function(report)
                return report.flags.announcement and report.urgent
            end, is_companion_status = function(report) return report.status end,
                companion_status_text = function(enabled)
                    return enabled and 'DFCompanion: announcement forwarding enabled.'
                        or 'DFCompanion: announcement forwarding disabled.'
                end,
                latest_urgent_announcement_id = function() return latest_urgent end}
        end
        error('Unexpected module: ' .. name)
    end,
}
load_with_env(plugin_path, env)

local function fire(mode, current)
    local progressed = true
    while progressed do
        progressed = false
        for _, timer in ipairs(timers) do
            if timer.mode == mode and timer.callback and timer.due <= current then
                local callback = timer.callback
                timer.callback = nil
                callback()
                progressed = true
            end
        end
    end
end

local function advance_ticks(count)
    for _ = 1, count do
        now = now + 1
        game.cur_year_tick = game.cur_year_tick + 1
        if game.cur_year_tick == 403200 then
            game.cur_year = game.cur_year + 1
            game.cur_year_tick = 0
        end
        fire('ticks', now)
    end
end

local function advance_frames(count)
    frames = frames + count
    fire('frames', frames)
end

local session = assert(lifecycle.current_session())
assert(lifecycle.load_settings().checkin.event_turns == nil)
assert(not pcall(env.setCheckinEventTurns, 'stale', 'true'))
assert(not pcall(env.setCheckinEventTurns, session, 'invalid'))
local urgent_enabled = json.decode(env.setCheckinEventTurns(session, 'true'))
assert(urgent_enabled.event_turns and urgent_enabled.event_revision == 1
    and urgent_enabled.revision == 0)
assert(lifecycle.load_settings().checkin.event_turns == true)
assert(not pcall(env.setCheckinInterval, 'stale', '1200'))
assert(not pcall(env.setCheckinInterval, session, '0'))
fail_ticks = true
assert(not pcall(env.setCheckinInterval, session, '1200'))
assert(lifecycle.load_settings().checkin.interval == nil)
assert(lifecycle.load_settings().checkin.revision == 0)
fail_ticks = false
local enabled = json.decode(env.setCheckinInterval(session, '1200'))
assert(enabled.interval == 1200 and enabled.revision == 1 and enabled.event_turns)
local urgent_disabled = json.decode(env.setCheckinEventTurns(session, 'false'))
assert(not urgent_disabled.event_turns and urgent_disabled.event_revision == 2
    and urgent_disabled.revision == 1)
advance_frames(600)
advance_ticks(1199)
assert(#sent == 0)
advance_ticks(1)
assert(#sent == 1 and sent[1].revision == 1,
    ('sent %d check-ins; %s'):format(#sent, table.concat(errors, '; ')))
assert(lifecycle.load_settings().checkin.pending_date == nil)

available = false
advance_ticks(1200)
assert(lifecycle.load_settings().checkin.pending_tick ~= nil)
advance_ticks(1200)
local latest = lifecycle.load_settings().checkin.pending_tick
available = true
advance_frames(300)
assert(#sent == 2 and sent[2].tick == latest)
assert(lifecycle.load_settings().checkin.pending_date == nil)

env.setCheckinInterval(session, '')
advance_ticks(1200)
assert(#sent == 2 and lifecycle.load_settings().checkin.interval == nil)
env.setCheckinInterval(session, '1200')
advance_ticks(600)
local saved_state = saved[site]['dfcompanion/settings']
local saved_tick = game.cur_year_tick
advance_ticks(100)
loaded = false
fake.onStateChange.dfcompanion_lifecycle(env.SC_MAP_UNLOADED)
saved[site]['dfcompanion/settings'] = saved_state
game.cur_year_tick = saved_tick
loaded = true
fake.onStateChange.dfcompanion_lifecycle(env.SC_MAP_LOADED)
local restored_session = assert(lifecycle.current_session())
assert(restored_session ~= session)
advance_ticks(599)
assert(#sent == 2)
advance_ticks(1)
assert(#sent == 3)
assert(not pcall(env.setCheckinInterval, session, '1200'))
assert(not pcall(env.setCheckinEventTurns, session, 'true'))
assert(lifecycle.load_settings().checkin.event_turns == false)

env.setCheckinInterval(restored_session, '')
game.cur_year_tick = 403200 - 600
env.setCheckinInterval(restored_session, '1200')
advance_ticks(1199)
assert(#sent == 3)
advance_ticks(1)
assert(#sent == 4 and sent[4].date == '251-01-01:600')
assert(not paused)

sent_urgent = {}
eventful.onReport.dfcompanion(7)
eventful.onReport.dfcompanion(8)
assert(#sent_urgent == 0)
eventful.onReport.dfcompanion(1)
assert(#sent_urgent == 1 and sent_urgent[1].id == 1 and sent_urgent[1].text == nil,
    ('urgent sends: %s; errors: %s'):format(json.encode(sent_urgent), table.concat(errors, '; ')))
available = false
eventful.onReport.dfcompanion(3)
eventful.onReport.dfcompanion(5)
eventful.onReport.dfcompanion(2)
assert(paused and env.pending_event.id == 5)
available = true
eventful.onReport.dfcompanion(4)
assert(env.pending_event.id == 5)
fake.onStateChange.dfcompanion(env.SC_UNPAUSED)
assert(env.pending_event == nil and sent_urgent[#sent_urgent].id == 5)

env.dfhack_flags = {enable = true, enable_state = false}
load_with_env(plugin_path, env)
local disabled_status = status_by_id[#status_by_id]
assert(sent_urgent[#sent_urgent].id == disabled_status.id)
latest_urgent = '13'
env.dfhack_flags = {enable = true, enable_state = true}
load_with_env(plugin_path, env)
assert(sent_urgent[#sent_urgent].id == status_by_id[#status_by_id].id)
assert(sent_urgent[#sent_urgent].id > 13)
local before = #sent_urgent
eventful.onReport.dfcompanion(status_by_id[#status_by_id].id)
assert(#sent_urgent == before, 'status callback must not resend a directly submitted ID')

env.setCheckinEventTurns(restored_session, 'true')
lifecycle.clear_session()
site = 2
local other_session = assert(lifecycle.current_session())
assert(lifecycle.load_settings().checkin.event_turns == nil)
assert(not pcall(env.setCheckinEventTurns, restored_session, 'false'))
env.setCheckinEventTurns(other_session, 'false')
site = 1
lifecycle.clear_session()
assert(lifecycle.load_settings().checkin.event_turns == true)

site = 3
lifecycle.clear_session()
local atomic_session = assert(lifecycle.current_session())
local original_writes = writes
assert(not pcall(env.saveFortressSettings, 'stale', 'persona', 'true', 'true'))
assert(not pcall(env.saveFortressSettings, atomic_session, 'persona', 'invalid', 'true'))
fail_ticks = true
assert(not pcall(env.saveFortressSettings, atomic_session, 'persona', 'true', 'true'))
fail_ticks = false
assert(writes == original_writes and not saved[site])

local combined = json.decode(env.saveFortressSettings(atomic_session, 'persona', 'true', 'true'))
local stored = lifecycle.load_settings(atomic_session)
assert(writes == original_writes + 1 and stored.persona_id == 'persona')
assert(combined.interval == 1200 and combined.event_turns
    and stored.checkin.interval == 1200 and stored.checkin.event_turns)
combined = json.decode(env.saveFortressSettings(atomic_session, 'other', 'false', 'true'))
stored = lifecycle.load_settings(atomic_session)
assert(writes == original_writes + 2 and stored.persona_id == 'other')
assert(combined.interval == 1200 and combined.revision == 1
    and not combined.event_turns and combined.event_revision == 2)
local before_failure = saved[site]['dfcompanion/settings']
fail_save = true
assert(not pcall(env.saveFortressSettings, atomic_session, 'another', 'true', 'false'))
fail_save = false
assert(saved[site]['dfcompanion/settings'] == before_failure and writes == original_writes + 2)
local before_delivery = #sent
advance_ticks(1200)
assert(#sent == before_delivery + 1, 'failed save must restore the previous timer')

print('Check-in scheduler tests passed.')
