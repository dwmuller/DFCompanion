local root, installed_root = ...
assert(root)
local lifecycle_path = installed_root
    and installed_root .. '\\hack\\lua\\dfcompanion\\internal\\lifecycle.lua'
    or root .. '\\lua\\dfcompanion\\internal\\lifecycle.lua'
local plugin_path = installed_root
    and installed_root .. '\\hack\\scripts\\dfcompanion.lua'
    or root .. '\\lua\\plugin\\dfcompanion.lua'
local json = require('json')
local raw, persona_raw, checkin_raw
local session = 'first'
local writes = 0
local messages = {}
local fake_dfhack = {
    random = {new = function() return {random = function() return 1 end} end},
    world = {
        isFortressMode = function() return true end,
        getCurrentSite = function() return {id = 1, name = {}} end,
    },
    isSiteLoaded = function() return true end,
    isMapLoaded = function() return true end,
    isWorldLoaded = function() return true end,
    translation = {translateName = function() return 'Test fortress' end},
    persistent = {
        getSiteDataString = function(key)
            if key == 'dfcompanion/persona' then return persona_raw end
            if key == 'dfcompanion/checkin' then return checkin_raw end
            return raw
        end,
        saveSiteData = function(key, state)
            local encoded = json.encode(state, {pretty = false})
            if key == 'dfcompanion/persona' then
                persona_raw = encoded
            elseif key == 'dfcompanion/checkin' then
                checkin_raw = encoded
            else
                raw = encoded
            end
            writes = writes + 1
        end,
        deleteSiteData = function(key)
            if key == 'dfcompanion/persona' then
                persona_raw = nil
            elseif key == 'dfcompanion/checkin' then
                checkin_raw = nil
            else
                raw = nil
            end
            writes = writes + 1
        end,
    },
    onStateChange = {},
    printerr = function(message) table.insert(messages, message) end,
}

local function load_with_env(path, env, ...)
    setmetatable(env, {__index = _G})
    return assert(loadfile(path, 't', env))(...)
end

local lifecycle = load_with_env(lifecycle_path, {
    dfhack = fake_dfhack,
    require = function(name)
        assert(name == 'dfcompanion.internal.common')
        return {json = json}
    end,
})

local persona_session = lifecycle.current_session()
lifecycle.save_fortress_persona(persona_session, 'persona-123')
local saved_persona = persona_raw
assert(json.decode(saved_persona).persona_id == 'persona-123')
local lifecycle_snapshot = json.decode(lifecycle.lifecycle_state())
assert(lifecycle_snapshot.fortress_persona_id == 'persona-123')
persona_raw = json.encode({version = 1, persona_id = 'invalid' .. string.char(1)})
lifecycle_snapshot = json.decode(lifecycle.lifecycle_state())
assert(lifecycle_snapshot.fortress_persona_id == 'invalid-persona-selection')
persona_raw = saved_persona
local persona_writes = writes
local ok = pcall(function()
    lifecycle.save_fortress_persona(persona_session, 'invalid' .. string.char(1))
end)
assert(not ok and writes == persona_writes and persona_raw == saved_persona)

for _, version in ipairs{1, 2, 5} do
    for _, what in ipairs{'history', 'notes'} do
        raw = json.encode({version = version, chat_history = 'combined'})
        local before, count = raw, writes
        local ok, err = pcall(lifecycle.clear_chat_data, what)
        assert(not ok and tostring(err):find('cannot be cleared separately', 1, true))
        assert(raw == before and writes == count)
    end
end

local current_session = lifecycle.current_session()
local knowledge = '{"reference":{"fingerprint":"sha256-v1:test"}}'
raw = json.encode({version = 3, enabled = false, game_date = '250-01-01:0',
    chat_history = 'old-history', chat_notes = 'old-notes'})
assert(lifecycle.save_chat_state(current_session, '250-01-02:0', 'history', 'notes', knowledge) == 'true')
local saved = json.decode(raw)
assert(saved.version == 4 and saved.enabled == false)
assert(saved.knowledge_versions == knowledge)
local loaded = json.decode(lifecycle.load_chat_state(current_session):sub(7))
assert(loaded.knowledge_versions == knowledge and loaded.chat_history == 'history')
for _, what in ipairs{'history', 'notes'} do
    lifecycle.clear_chat_data(what)
    saved = json.decode(raw)
    assert(saved.knowledge_versions == knowledge and saved.game_date == '250-01-02:0')
end
loaded = json.decode(lifecycle.load_chat_state(current_session):sub(7))
assert(loaded.knowledge_versions == knowledge)
assert(loaded.chat_history == nil and loaded.chat_notes == nil)

local before_invalid = raw
assert(not pcall(lifecycle.save_chat_state, current_session, '250-01-02:0', 'history', 'notes'))
assert(not pcall(lifecycle.save_chat_state, current_session, '250-01-02:0', nil, 'notes', knowledge))
assert(raw == before_invalid)

for _, what in ipairs{'history', 'notes'} do
    raw = json.encode({version = 3, enabled = false, game_date = '250-01-01:0',
        chat_history = 'history', chat_notes = 'notes'})
    lifecycle.clear_chat_data(what)
    local state = json.decode(raw)
    assert(state.enabled == false)
    assert(state[what == 'history' and 'chat_history' or 'chat_notes'] == nil)
    assert(state[what == 'history' and 'chat_notes' or 'chat_history'] ~= nil)
end

local prompt
local plugin_lifecycle = setmetatable({
    current_session = function() return session end,
    require_session = function(expected)
        assert(expected == session, 'session mismatch')
    end,
    save_enabled_state = function() end,
}, {__index = lifecycle})
local eventful = {onReport = {}, eventType = {REPORT = 1}, enableEvent = function() end}
local env = {
    dfhack = fake_dfhack,
    dfhack_flags = {},
    enabled = false,
    COLOR_LIGHTRED = 12,
    require = function(name)
        if name == 'json' then return json end
        if name == 'plugins.luasocket' then return {} end
        if name == 'plugins.eventful' then return eventful end
        if name == 'rpc.dfcompanion' then return {} end
        if name == 'dfcompanion.internal.lifecycle' then return plugin_lifecycle end
        if name == 'dfcompanion.internal.reports' then return {} end
        if name == 'gui.dialogs' then
            return {showYesNoPrompt = function(title, text, color, accept)
                prompt = {title = title, text = text, color = color, accept = accept}
            end}
        end
        error('Unexpected module: ' .. name)
    end,
}
local function run_command(command)
    prompt = nil
    env.enabled = false
    load_with_env(plugin_path, env, command)
    assert(prompt and prompt.text:find('cannot be undone', 1, true))
end

for _, command in ipairs{'clear-history', 'clear-notes', 'clear-all'} do
    raw = json.encode({version = 3, game_date = '250-01-01:0',
        chat_history = 'history', chat_notes = 'notes'})
    local before, count = raw, writes
    run_command(command)
    assert(raw == before and writes == count) -- cancelling does not call accept
    prompt.accept()
    assert(writes == count + 1)
    if command == 'clear-all' then
        assert(raw == nil)
        assert(persona_raw == saved_persona)
    end
end

raw = json.encode({version = 2, chat_history = 'combined'})
local legacy, legacy_writes = raw, writes
run_command('clear-history')
prompt.accept()
assert(raw == legacy and writes == legacy_writes)
assert(messages[#messages]:find('cannot be cleared separately', 1, true))

raw = json.encode({version = 3, chat_history = 'history'})
local before, count = raw, writes
run_command('clear-all')
session = 'second'
prompt.accept()
assert(raw == before and writes == count)
assert(messages[#messages]:find('session mismatch', 1, true))

print('Chat-data recovery tests passed.')
