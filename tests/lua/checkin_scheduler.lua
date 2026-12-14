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
local game = {cur_year = 250, cur_year_tick = 50}
local available = true
local fail_ticks = false
local sent = {}
local errors = {}

local fake = {
    random = {new = function()
        return {random = function() random = random + 1; return random end}
    end},
    world = {
        isFortressMode = function() return loaded end,
        getCurrentSite = function() return {id = site, name = {}} end,
        SetPauseState = function() error('check-in must not pause the game') end,
    },
    isMapLoaded = function() return loaded end,
    isWorldLoaded = function() return loaded end,
    isSiteLoaded = function() return loaded end,
    translation = {translateName = function() return 'Test fortress' end},
    persistent = {
        getSiteDataString = function(key) return saved[site] and saved[site][key] end,
        saveSiteData = function(key, state)
            saved[site] = saved[site] or {}
            saved[site][key] = json.encode(state, {pretty = false})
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
    df = {global = game},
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
assert(not pcall(env.setCheckinInterval, 'stale', '1200'))
assert(not pcall(env.setCheckinInterval, session, '0'))
fail_ticks = true
assert(not pcall(env.setCheckinInterval, session, '1200'))
assert(lifecycle.load_checkin_state().interval == nil)
assert(lifecycle.load_checkin_state().revision == 0)
fail_ticks = false
local enabled = json.decode(env.setCheckinInterval(session, '1200'))
assert(enabled.interval == 1200 and enabled.revision == 1)
advance_frames(600)
advance_ticks(1199)
assert(#sent == 0)
advance_ticks(1)
assert(#sent == 1 and sent[1].revision == 1,
    ('sent %d check-ins; %s'):format(#sent, table.concat(errors, '; ')))
assert(lifecycle.load_checkin_state().pending_date == nil)

available = false
advance_ticks(1200)
assert(lifecycle.load_checkin_state().pending_tick ~= nil)
advance_ticks(1200)
local latest = lifecycle.load_checkin_state().pending_tick
available = true
advance_frames(300)
assert(#sent == 2 and sent[2].tick == latest)
assert(lifecycle.load_checkin_state().pending_date == nil)

env.setCheckinInterval(session, '')
advance_ticks(1200)
assert(#sent == 2 and lifecycle.load_checkin_state().interval == nil)
env.setCheckinInterval(session, '1200')
advance_ticks(600)
local saved_state = saved[site]['dfcompanion/checkin']
local saved_tick = game.cur_year_tick
advance_ticks(100)
loaded = false
fake.onStateChange.dfcompanion_lifecycle(env.SC_MAP_UNLOADED)
saved[site]['dfcompanion/checkin'] = saved_state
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

env.setCheckinInterval(restored_session, '')
game.cur_year_tick = 403200 - 600
env.setCheckinInterval(restored_session, '1200')
advance_ticks(1199)
assert(#sent == 3)
advance_ticks(1)
assert(#sent == 4 and sent[4].date == '251-01-01:600')

print('Check-in scheduler tests passed.')
