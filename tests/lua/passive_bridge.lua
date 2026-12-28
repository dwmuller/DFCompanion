local root = assert(...)
local lifecycle_path = root .. '\\lua\\scripts_modinstalled\\internal\\dfcompanion\\lifecycle.lua'
local plugin_path = root .. '\\lua\\scripts_modinstalled\\dfcompanion.lua'
local json = require('json')
local raw
local loaded = true
local random = 0
local messages = {}
local fake = {
    random = {new = function()
        return {random = function() random = random + 1; return random end}
    end},
    world = {
        isFortressMode = function() return loaded end,
        getCurrentSite = function() return {id = 1, name = {}} end,
    },
    isMapLoaded = function() return loaded end,
    isSiteLoaded = function() return loaded end,
    isWorldLoaded = function() return loaded end,
    translation = {translateName = function() return 'Test fortress' end},
    persistent = {
        getSiteDataString = function(key)
            if key == 'dfcompanion/chat' then return raw end
        end,
        saveSiteData = function(key, state)
            assert(key == 'dfcompanion/chat')
            raw = json.encode(state, {pretty = false})
        end,
    },
    dfcompanion_scheduled_events = {generation = 2, events = {1}, retry = 1},
    onStateChange = {dfcompanion = function() error('old callback called') end},
    gui = {showPopupAnnouncement = function() end},
    printerr = function(message) table.insert(messages, message) end,
}
local game = {global = {pause_state = false}}
fake.world.SetPauseState = function(value) game.global.pause_state = value end
local function load_with_env(path, env, ...)
    assert(loadfile(path, 't', setmetatable(env, {__index = _G})))(...)
    return env
end
local lifecycle = load_with_env(lifecycle_path, {
    dfhack = fake, df = game,
    reqscript = function(name)
        assert(name == 'internal/dfcompanion/common')
        return {json = json}
    end,
})
local first = assert(lifecycle.current_session())
raw = '{"version":1,"enabled":false,"messages":[]}'
local restored = json.decode(lifecycle.load_chat_state(first):sub(6))
assert(restored.enabled == nil and #restored.messages == 0)
assert(lifecycle.save_chat_state(first, '00250-01-01F00:00:00', 'history', 'notes', '') == 'true')
assert(json.decode(raw).enabled == nil)
assert(json.decode(lifecycle.load_chat_state(first):sub(7)).chat_history == 'history')

local eventful = {onReport = {dfcompanion = function() error('old callback called') end}}
local env = {
    dfhack = fake, df = game, dfhack_flags = {module = true},
    SC_MAP_LOADED = 1, SC_MAP_UNLOADED = 2, SC_PAUSED = 3,
    package = {loaded = {}},
    reqscript = function(name)
        if name == 'internal/dfcompanion/lifecycle' then return lifecycle end
        if name == 'internal/dfcompanion/rpc.dfcompanion' then return {} end
        error('Unexpected module: ' .. name)
    end,
    require = function(name)
        if name == 'plugins.eventful' then return eventful end
        error('Unexpected module: ' .. name)
    end,
}
load_with_env(plugin_path, env)
assert(eventful.onReport.dfcompanion == nil and fake.onStateChange.dfcompanion == nil)
assert(fake.dfcompanion_scheduled_events.generation == 3)
assert(#fake.dfcompanion_scheduled_events.events == 0 and not fake.dfcompanion_scheduled_events.retry)
assert(not game.global.pause_state)
loaded = false
fake.onStateChange.dfcompanion_lifecycle(env.SC_MAP_UNLOADED)
assert(lifecycle.current_session() == nil)
loaded = true
fake.onStateChange.dfcompanion_lifecycle(env.SC_MAP_LOADED)
local second = assert(lifecycle.current_session())
assert(second ~= first and not pcall(lifecycle.load_chat_state, first))
assert(lifecycle.pause_for_ai_block('blocked') == 'true')
fake.onStateChange.dfcompanion_lifecycle(env.SC_PAUSED)
assert(#messages == 1 and messages[1]:find('blocked', 1, true))
print('Passive bridge tests passed.')
