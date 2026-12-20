local root, installed_root = ...
assert(root)
local lifecycle_path = installed_root
    and installed_root .. '\\hack\\lua\\dfcompanion\\internal\\lifecycle.lua'
    or root .. '\\lua\\dfcompanion\\internal\\lifecycle.lua'
local facade_path = installed_root
    and installed_root .. '\\hack\\lua\\rpc\\dfcompanion.lua'
    or root .. '\\lua\\rpc\\dfcompanion.lua'
local json = require('json')
local data, writes, random = {}, 0, 0
local fail_write = false
local fake = {
    random = {new = function()
        return {random = function() random = random + 1; return random end}
    end},
    world = {
        isFortressMode = function() return true end,
        getCurrentSite = function() return {id = 1, name = {}} end,
    },
    isMapLoaded = function() return true end,
    isSiteLoaded = function() return true end,
    isWorldLoaded = function() return true end,
    translation = {translateName = function() return 'Test fortress' end},
    persistent = {
        getSiteDataString = function(key) return data[key] end,
        saveSiteData = function(key, value)
            if fail_write then error('simulated persistence failure') end
            data[key] = json.encode(value, {pretty = false})
            writes = writes + 1
        end,
    },
}
local game = {global = {cur_year = 250, cur_year_tick = 50, pause_state = true}}
local function load_with_env(path, env)
    return assert(loadfile(path, 't', setmetatable(env, {__index = _G})))()
end
local lifecycle = load_with_env(lifecycle_path, {
    dfhack = fake, df = game,
    require = function(name)
        assert(name == 'dfcompanion.internal.common')
        return {json = json, z_offset = function() end,
            format_date = function() return '250-01-01:50' end}
    end,
})
local reports = {
    poll_urgent_announcements = function(cursor)
        assert(cursor == '4')
        return {ids = {5}, last_scanned_id = 5, has_more = false, retention_gap = false}
    end,
}
setmetatable(reports, {__index = function() return function() end end})
local stub = setmetatable({}, {__index = function() return function() end end})
local env
env = {
    df = game,
    mkmodule = function() return setmetatable({}, {__index = env}) end,
    reqscript = function() return {} end,
    require = function(name)
        if name == 'json' then return json end
        if name == 'dfcompanion.internal.lifecycle' then return lifecycle end
        if name == 'dfcompanion.internal.reports' then return reports end
        return stub
    end,
}
local facade = load_with_env(facade_path, env)
local session = assert(lifecycle.current_session())
data['dfcompanion/persona'] = '{"version":1,"persona_id":"legacy"}'
local before_readonly = writes
assert(json.decode(facade.lifecycle_state_read_only()).fortress_persona_id == 'legacy')
assert(json.decode(facade.poll_signals_read_only(session, '4')).ids[1] == 5)
assert(writes == before_readonly and data['dfcompanion/settings'] == nil)
data['dfcompanion/persona'] = nil
assert(not pcall(facade.save_settings, 'stale', 'persona', 'true', 'true'))
assert(not pcall(facade.set_checkin_interval, session, '0'))
local initial_writes = writes
local combined = json.decode(facade.save_settings(session, 'persona', 'true', 'true'))
local saved = lifecycle.load_settings(session)
local due = 250 * 403200 + 50 + 1200
assert(writes == initial_writes + 1 and saved.persona_id == 'persona')
assert(combined.interval == 1200 and combined.revision == 1 and combined.event_turns)
assert(saved.checkin.next_due == due)
local signals = json.decode(facade.poll_signals(session, '4'))
assert(signals.ids[1] == 5 and signals.paused and signals.game_tick == due - 1200)
assert(signals.checkin.next_due == due and signals.checkin.revision == 1)
assert(not pcall(facade.poll_signals, 'stale', '4'))
assert(not pcall(facade.advance_checkin, 'stale', '1', tostring(due), '', tostring(due + 1200)))
assert(not pcall(facade.advance_checkin, session, '2', tostring(due), '', tostring(due + 1200)))
assert(not pcall(facade.advance_checkin, session, '1', tostring(due + 1), '', tostring(due + 1200)))
assert(lifecycle.load_settings(session).checkin.next_due == due)

fail_write = true
assert(not pcall(facade.advance_checkin, session, '1', tostring(due), '', tostring(due + 1200)))
fail_write = false
assert(lifecycle.load_settings(session).checkin.next_due == due)
assert(facade.advance_checkin(session, '1', tostring(due), '', tostring(due + 1200)) == 'true')
saved = lifecycle.load_settings(session)
assert(saved.persona_id == 'persona' and saved.checkin.next_due == due + 1200)

saved.checkin.pending_tick = due
saved.checkin.pending_date = '250-01-01:50'
lifecycle.save_settings(session, nil, saved.checkin)
assert(not pcall(facade.advance_checkin, session, '1', tostring(due + 1200), '', tostring(due + 2400)))
assert(facade.advance_checkin(session, '1', tostring(due + 1200), tostring(due),
    tostring(due + 2400)) == 'true')
saved = lifecycle.load_settings(session)
assert(saved.checkin.pending_tick == nil and saved.checkin.pending_date == nil)
assert(saved.checkin.next_due == due + 2400)
assert(json.decode(facade.set_checkin_interval(session, '')).interval == nil)
assert(lifecycle.load_settings(session).checkin.next_due == nil)
print('Polling settings tests passed.')
