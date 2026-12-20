local root, installed_root = ...
assert(root)
local lifecycle_path = installed_root
    and installed_root .. '\\hack\\lua\\dfcompanion\\internal\\lifecycle.lua'
    or root .. '\\lua\\dfcompanion\\internal\\lifecycle.lua'
local plugin_path = installed_root
    and installed_root .. '\\hack\\scripts\\dfcompanion.lua'
    or root .. '\\lua\\plugin\\dfcompanion.lua'
local json = require('json')
local raw, persona_raw, checkin_raw, settings_raw
local session = 'first'
local writes = 0
local reads = 0
local fail_write = false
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
            reads = reads + 1
            if key == 'dfcompanion/settings' then return settings_raw end
            if key == 'dfcompanion/persona' then return persona_raw end
            if key == 'dfcompanion/checkin' then return checkin_raw end
            return raw
        end,
        saveSiteData = function(key, state)
            if fail_write then error('simulated persistence failure') end
            local encoded = json.encode(state, {pretty = false})
            if key == 'dfcompanion/settings' then
                settings_raw = encoded
            elseif key == 'dfcompanion/persona' then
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
persona_raw = '{"version":1,"persona_id":"persona-123"}'
checkin_raw = '{"version":1,"interval":1200,"next_due":2400,"revision":3,"event_turns":true}'
local legacy_persona, legacy_checkin = persona_raw, checkin_raw
assert(lifecycle.save_settings(persona_session, 'updated') == 'true')
local first_save = lifecycle.load_settings(persona_session)
assert(first_save.persona_id == 'updated' and first_save.checkin.interval == 1200
    and writes == 1 and persona_raw == legacy_persona and checkin_raw == legacy_checkin)
settings_raw = nil
local before_migration = writes
local readonly_settings = lifecycle.load_settings(persona_session, true)
assert(readonly_settings.persona_id == 'persona-123' and writes == before_migration)
local readonly_snapshot = json.decode(lifecycle.lifecycle_state(true))
assert(readonly_snapshot.fortress_persona_id == 'persona-123' and writes == before_migration)
local migrated = lifecycle.load_settings(persona_session)
assert(migrated.persona_id == 'persona-123' and migrated.checkin.interval == 1200)
assert(writes == before_migration + 1 and persona_raw == legacy_persona
    and checkin_raw == legacy_checkin)
local saved_persona = settings_raw
assert(json.decode(saved_persona).persona_id == 'persona-123')
local before_reads = reads
local before_writes = writes
local lifecycle_snapshot = json.decode(lifecycle.lifecycle_state())
assert(lifecycle_snapshot.fortress_persona_id == 'persona-123')
assert(lifecycle_snapshot.checkin.interval == 1200 and reads == before_reads + 1)
assert(writes == before_writes)
local persona_writes = writes
local ok = pcall(function()
    lifecycle.save_settings(persona_session, 'invalid' .. string.char(1))
end)
assert(not ok and writes == persona_writes and settings_raw == saved_persona)

assert(not pcall(lifecycle.save_settings, 'stale', 'other'))
assert(not pcall(lifecycle.load_settings, 'stale'))
assert(settings_raw == saved_persona and writes == persona_writes)
assert(not pcall(lifecycle.save_settings, persona_session, 'other',
    {version = 1, revision = 0, interval = 0}))
assert(settings_raw == saved_persona and writes == persona_writes)

fail_write = true
assert(not pcall(lifecycle.save_settings, persona_session, 'other',
    {version = 1, revision = 4}))
fail_write = false
assert(settings_raw == saved_persona and writes == persona_writes)

assert(lifecycle.save_settings(persona_session, 'other') == 'true')
local updated = lifecycle.load_settings(persona_session)
assert(updated.persona_id == 'other' and updated.checkin.interval == 1200
    and updated.checkin.event_turns == true)
assert(writes == persona_writes + 1)
assert(lifecycle.save_settings(persona_session, nil, {version = 1, revision = 4}) == 'true')
updated = lifecycle.load_settings(persona_session)
assert(updated.persona_id == 'other' and updated.checkin.interval == nil
    and updated.checkin.next_due == nil and updated.checkin.revision == 4)
assert(lifecycle.save_settings(persona_session, '') == 'true')
updated = lifecycle.load_settings(persona_session)
assert(updated.persona_id == nil and updated.checkin.revision == 4)
assert(lifecycle.save_settings(persona_session) == 'true')
assert(lifecycle.load_settings(persona_session).persona_id == nil)

local before_combined = writes
assert(lifecycle.save_settings(persona_session, 'combined',
    {version = 1, revision = 5, event_turns = false}) == 'true')
updated = lifecycle.load_settings(persona_session)
assert(updated.persona_id == 'combined' and updated.checkin.revision == 5
    and updated.checkin.event_turns == false and writes == before_combined + 1)
settings_raw = '{"version":1,"persona_id":"bad\\nvalue","checkin":{"version":1,"revision":0}}'
local corrupt_settings, corrupt_writes = settings_raw, writes
assert(not pcall(lifecycle.load_settings, persona_session))
assert(not pcall(lifecycle.save_settings, persona_session, 'valid'))
assert(settings_raw == corrupt_settings and writes == corrupt_writes)

settings_raw = nil
checkin_raw = '{"version":1,"revision":-1}'
local migration_writes = writes
assert(not pcall(lifecycle.load_settings, persona_session))
assert(settings_raw == nil and writes == migration_writes and persona_raw == legacy_persona)
checkin_raw = legacy_checkin
fail_write = true
assert(not pcall(lifecycle.load_settings, persona_session))
fail_write = false
assert(settings_raw == nil and persona_raw == legacy_persona and checkin_raw == legacy_checkin)
persona_raw = json.encode({version = 1, persona_id = 'invalid' .. string.char(1)})
assert(lifecycle.load_settings(persona_session).persona_id == 'invalid-persona-selection')
assert(lifecycle.save_settings(persona_session, 'persona-123') == 'true')
saved_persona = settings_raw

local current_session = lifecycle.current_session()
local saved_checkin = checkin_raw
local knowledge = '{"reference":{"fingerprint":"sha256-v1:test"}}'
raw = json.encode({version = 3, enabled = false, game_date = '250-01-01:0',
    chat_history = 'old-history', chat_notes = 'old-notes'})
assert(lifecycle.save_chat_state(current_session, '250-01-02:0', 'history', 'notes', knowledge) == 'true')
local saved = json.decode(raw)
assert(saved.version == 4 and saved.enabled == nil)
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
    assert(settings_raw == saved_persona)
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
