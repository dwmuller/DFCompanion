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

local current_session = lifecycle.current_session()
checkin_raw = '{"version":1,"interval":1200,"revision":3}'
local saved_checkin = checkin_raw
local knowledge = '{"reference":{"fingerprint":"sha256-v1:test"}}'
raw = json.encode({version = 3, enabled = false, game_date = '250-01-01:0',
    chat_history = 'old-history', chat_notes = 'old-notes'})
assert(lifecycle.save_chat_state(current_session, '250-01-02:0', 'history', 'notes', knowledge) == 'true')
local saved = json.decode(raw)
assert(saved.version == 4 and saved.enabled == false)
assert(saved.knowledge_versions == knowledge)
local loaded = json.decode(lifecycle.load_chat_state(current_session):sub(7))
assert(loaded.knowledge_versions == knowledge and loaded.chat_history == 'history')
local before_invalid = raw
assert(not pcall(lifecycle.save_chat_state, current_session, '250-01-02:0', 'history', 'notes'))
assert(not pcall(lifecycle.save_chat_state, current_session, '250-01-02:0', nil, 'notes', knowledge))
assert(raw == before_invalid)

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
    qerror = error,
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

for _, stored in ipairs{
    json.encode({version = 3, enabled = false, chat_history = 'history', chat_notes = 'notes'}),
    json.encode({version = 2, chat_history = 'combined'}),
    'unreadable saved data',
} do
    raw = stored
    local before, count = raw, writes
    run_command('clear-all')
    assert(raw == before and writes == count) -- cancelling does not call accept
    prompt.accept()
    assert(writes == count + 1)
    assert(raw == nil)
    assert(persona_raw == saved_persona)
    assert(checkin_raw == saved_checkin)
end

for _, command in ipairs{'clear-history', 'clear-notes'} do
    raw = json.encode({version = 3, chat_history = 'history', chat_notes = 'notes'})
    local before, count = raw, writes
    local ok = pcall(load_with_env, plugin_path, env, command)
    assert(not ok and raw == before and writes == count)
end

raw = json.encode({version = 3, chat_history = 'history'})
local before, count = raw, writes
run_command('clear-all')
session = 'second'
prompt.accept()
assert(raw == before and writes == count)
assert(messages[#messages]:find('session mismatch', 1, true))

fake_dfhack.isSiteLoaded = function() return false end
local no_site_raw, no_site_writes = raw, writes
local no_site_ok = pcall(load_with_env, plugin_path, env, 'clear-all')
assert(not no_site_ok and raw == no_site_raw and writes == no_site_writes)

print('Chat-data recovery tests passed.')
