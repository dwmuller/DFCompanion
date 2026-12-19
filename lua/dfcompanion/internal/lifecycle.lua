local common = require('dfcompanion.internal.common')
local json = common.json
local ui_z = common.ui_z
local z_offset = common.z_offset

local ai_block_pause_reason
dfhack.dfcompanion_session_state = dfhack.dfcompanion_session_state
    or {rng = dfhack.random.new()}
local session_state = dfhack.dfcompanion_session_state
local CHAT_STATE_KEY = 'dfcompanion/chat'
local SETTINGS_KEY = 'dfcompanion/settings'
local LEGACY_PERSONA_KEY = 'dfcompanion/persona'
local LEGACY_CHECKIN_KEY = 'dfcompanion/checkin'
local INVALID_PERSONA_ID = 'invalid-persona-selection'
-- Version 4 adds an uncompressed knowledge_versions entry. Version 3 split
-- history and notes; versions 1 and 2 stored them together.
local SAVED_STATE_VERSION = 4
local MAX_ENCODED_CHAT_BYTES = 2 * 1024 * 1024

local function start_session()
    session_state.id = ('%x-%08x%08x%08x%08x'):format(
        os.time(), session_state.rng:random(), session_state.rng:random(),
        session_state.rng:random(), session_state.rng:random())
    return session_state.id
end

local function clear_session()
    session_state.id = nil
end

local function current_session()
    if not dfhack.isMapLoaded() or not dfhack.world.isFortressMode()
        or not dfhack.isSiteLoaded() then
        return nil
    end
    return session_state.id or start_session()
end

local function pause_for_ai_block(reason)
    if not dfhack.world.isFortressMode() or not dfhack.isSiteLoaded() then
        error('Cannot pause Dwarf Fortress because no fortress is loaded.')
    end
    if df.global.pause_state then
        return 'false'
    end
    local previous_reason = ai_block_pause_reason
    ai_block_pause_reason = tostring(reason or '')
    local ok, err = pcall(function() dfhack.world.SetPauseState(true) end)
    if not ok then
        ai_block_pause_reason = previous_reason
        error(err)
    end
    return 'true'
end

local function take_ai_block_pause_reason()
    local reason = ai_block_pause_reason
    ai_block_pause_reason = nil
    return reason or ''
end

local function game_date()
    return common.format_date(df.global.cur_year, df.global.cur_year_tick)
end

local function fortress_name()
    local site = dfhack.world.getCurrentSite()
    if not site then
        return ''
    end
    local native = dfhack.translation.translateName(site.name, false)
    local english = dfhack.translation.translateName(site.name, true)
    if native == '' or native == english then
        return english
    end
    return native .. ', "' .. english .. '"'
end

-- Returns the loaded site. When `expected_session` is given, it must match the
-- current fortress session, which also covers reloads of the same site.
local function require_chat_site(expected_session)
    if not dfhack.world.isFortressMode() or not dfhack.isSiteLoaded() then
        error('Cannot access saved chat state because no fortress site is loaded.')
    end
    local site = dfhack.world.getCurrentSite()
    if not site then
        error('Cannot identify the loaded fortress site.')
    end
    if expected_session ~= nil and expected_session ~= current_session() then
        error('session mismatch: the fortress session changed before chat state could be accessed.')
    end
    return site
end

-- Fails unless a fortress is loaded and `expected_session` is its current
-- session, so a stale caller cannot read or change a different activation.
local function require_session(expected_session)
    local current = current_session()
    if current == nil then
        error('session mismatch: no fortress is loaded.')
    end
    if expected_session ~= current then
        error('session mismatch: the fortress session changed.')
    end
end

local function validate_checkin_state(state)
    if type(state) ~= 'table' or state.version ~= 1
        or type(state.revision) ~= 'number' or state.revision < 0
        or state.revision % 1 ~= 0 or state.revision > 2147483647
        or (state.event_turns ~= nil and type(state.event_turns) ~= 'boolean')
        or (state.event_revision ~= nil and
            (type(state.event_revision) ~= 'number' or state.event_revision < 0
                or state.event_revision % 1 ~= 0 or state.event_revision > 2147483647)) then
        error('Saved check-in settings are invalid.')
    end
    if state.interval == nil then
        if state.next_due ~= nil or state.pending_date ~= nil or state.pending_tick ~= nil then
            error('Disabled check-in settings contain pending work.')
        end
    elseif type(state.interval) ~= 'number' or state.interval < 1
        or state.interval % 1 ~= 0 or state.interval > 2147483647
        or type(state.next_due) ~= 'number' or state.next_due < 0
        or state.next_due % 1 ~= 0
        or (state.pending_date ~= nil and
            (type(state.pending_date) ~= 'string' or state.pending_date == ''))
        or (state.pending_date == nil) ~= (state.pending_tick == nil)
        or (state.pending_tick ~= nil and
            (type(state.pending_tick) ~= 'number' or state.pending_tick < 0
                or state.pending_tick % 1 ~= 0)) then
        error('Saved check-in settings are invalid.')
    end
end

local function valid_persona_id(persona_id)
    return type(persona_id) == 'string' and persona_id ~= ''
        and #persona_id <= 128 and not persona_id:find('%c')
end

-- Legacy keys are read only until a complete, validated settings record can be
-- committed. They remain untouched so a failed migration never loses data.
local function read_settings()
    local raw = dfhack.persistent.getSiteDataString(SETTINGS_KEY)
    if raw then
        local state = json.decode(raw)
        if type(state) ~= 'table' or state.version ~= 1
            or (state.persona_id ~= nil and not valid_persona_id(state.persona_id)) then
            error('Saved fortress settings are invalid.')
        end
        validate_checkin_state(state.checkin)
        return state, false
    end
    local persona_raw = dfhack.persistent.getSiteDataString(LEGACY_PERSONA_KEY)
    local checkin_raw = dfhack.persistent.getSiteDataString(LEGACY_CHECKIN_KEY)
    local state = {version = 1, checkin = {version = 1, revision = 0}}
    if persona_raw then
        local ok, persona = pcall(json.decode, persona_raw)
        state.persona_id = ok and type(persona) == 'table' and persona.version == 1
            and valid_persona_id(persona.persona_id) and persona.persona_id
            or INVALID_PERSONA_ID
    end
    if checkin_raw then
        state.checkin = json.decode(checkin_raw)
        validate_checkin_state(state.checkin)
    end
    return state, persona_raw ~= nil or checkin_raw ~= nil
end

local function load_settings(expected_session)
    require_chat_site(expected_session)
    local state, migrate = read_settings()
    if migrate then dfhack.persistent.saveSiteData(SETTINGS_KEY, state) end
    return state
end

-- Nil arguments preserve saved values; an empty Persona ID clears the
-- selection. A supplied check-in table replaces that entire section, allowing
-- pending work and the interval to be cleared with nil fields.
local function save_settings(expected_session, persona_id, checkin)
    require_chat_site(expected_session)
    if persona_id ~= nil and persona_id ~= '' and not valid_persona_id(persona_id) then
        error('Fortress Persona ID is invalid.')
    end
    if checkin ~= nil then validate_checkin_state(checkin) end
    local state = read_settings()
    if persona_id ~= nil then state.persona_id = persona_id ~= '' and persona_id or nil end
    if checkin ~= nil then state.checkin = checkin end
    dfhack.persistent.saveSiteData(SETTINGS_KEY, state)
    return 'true'
end
-- Probe for the session guard in rpc.dfcompanion: once the facade has verified
-- the caller's session, this just succeeds. AI tools call it first so that
-- every tool is session-checked, including those that use only DFHack's native
-- fortress reader and make no other guarded call. It is preferred over
-- `lifecycle_state` because it compares the session in Lua like every other
-- guard, builds no snapshot, and skips that function's companion-contact side
-- effect.
local function check_session()
    return 'true'
end

local function read_saved_state()
    local raw = dfhack.persistent.getSiteDataString(CHAT_STATE_KEY)
    if not raw then return nil end
    local state = json.decode(raw)
    if type(state) ~= 'table' then
        error('Saved companion state is not a table.')
    end
    if state.enabled ~= nil and type(state.enabled) ~= 'boolean' then
        error('Saved companion state has an invalid enabled flag.')
    end
    if state.version == 1 then
        return state, raw
    end
    if state.version ~= SAVED_STATE_VERSION and state.version ~= 3 and state.version ~= 2 then
        error('Saved companion state has an unsupported version: ' .. tostring(state.version))
    end
    if state.version == 2 then
        if state.chat_history == nil and state.enabled ~= nil then
            return state
        end
        if type(state.chat_history) ~= 'string' or state.chat_history == '' then
            error('Saved companion state has invalid chat history.')
        end
        if #state.chat_history > MAX_ENCODED_CHAT_BYTES then
            error('Saved encoded chat state exceeds the supported size limit.')
        end
        return state
    end
    for _, field in ipairs{'chat_history', 'chat_notes', 'knowledge_versions'} do
        local value = state[field]
        if value ~= nil and (type(value) ~= 'string' or value == '') then
            error('Saved companion state has invalid ' .. field .. '.')
        end
        if value and #value > MAX_ENCODED_CHAT_BYTES then
            error('Saved encoded ' .. field .. ' exceeds the supported size limit.')
        end
    end
    for _, field in ipairs{
        'newest_processed_urgent_announcement_id',
        'newest_processed_mundane_announcement_id',
    } do
        local value = state[field]
        if value ~= nil and (type(value) ~= 'number' or value < 0 or value % 1 ~= 0) then
            error('Saved companion state has invalid ' .. field .. '.')
        end
    end
    if state.chat_history or state.chat_notes or state.knowledge_versions then
        if type(state.game_date) ~= 'string' or state.game_date == '' then
            error('Saved companion state has an invalid game date.')
        end
    end
    return state
end

local function load_chat_state(expected_session)
    require_chat_site(expected_session or '')
    local state, legacy = read_saved_state()
    if not state then return '' end
    if legacy then
        if state.enabled == nil then return 'json:' .. legacy end
        state.enabled = nil
        return 'json:' .. json.encode(state, {pretty = false})
    end
    if state.version == 2 then
        if state.chat_history == nil then return '' end
        return 'zstd:' .. state.chat_history
    end
    if state.chat_history == nil and state.chat_notes == nil
        and state.knowledge_versions == nil
        and state.newest_processed_urgent_announcement_id == nil
        and state.newest_processed_mundane_announcement_id == nil then return '' end
    return 'split:' .. json.encode({
        game_date = state.game_date,
        chat_history = state.chat_history,
        chat_notes = state.chat_notes,
        knowledge_versions = state.knowledge_versions,
        newest_processed_urgent_announcement_id = state.newest_processed_urgent_announcement_id,
        newest_processed_mundane_announcement_id = state.newest_processed_mundane_announcement_id,
    }, {pretty = false})
end

local function load_enabled_state()
    require_chat_site()
    local saved = read_saved_state()
    if not saved then return nil end
    if saved.enabled == nil then return true end
    return saved.enabled
end

local function save_enabled_state(enabled)
    require_chat_site()
    if type(enabled) ~= 'boolean' then
        error('Companion enabled state must be a boolean.')
    end
    local saved = read_saved_state() or {version = SAVED_STATE_VERSION}
    saved.enabled = enabled
    dfhack.persistent.saveSiteData(CHAT_STATE_KEY, saved)
end

local function parse_announcement_id(value, field)
    if value == nil or value == '' then return nil end
    local number = tonumber(value)
    if not number or number < 0 or number % 1 ~= 0 then
        error('Saved announcement progress contains an invalid report ID for ' .. field .. '.')
    end
    return number
end

local function save_chat_state(expected_session, game_date, history, notes, knowledge_versions,
                               newest_processed_urgent_announcement_id,
                               newest_processed_mundane_announcement_id)
    require_chat_site(expected_session or '')
    newest_processed_urgent_announcement_id = parse_announcement_id(
        newest_processed_urgent_announcement_id, 'newest_processed_urgent_announcement_id')
    newest_processed_mundane_announcement_id = parse_announcement_id(
        newest_processed_mundane_announcement_id, 'newest_processed_mundane_announcement_id')
    if type(game_date) ~= 'string' or game_date == '' then
        error('Chat state must include a game date.')
    end
    if type(history) ~= 'string' or history == '' or type(notes) ~= 'string' or notes == '' then
        error('Encoded chat state must not be empty.')
    end
    for _, part in ipairs{history, notes} do
        if #part > MAX_ENCODED_CHAT_BYTES then
            error('Encoded chat state exceeds the supported size limit.')
        end
    end
    if type(knowledge_versions) ~= 'string' or #knowledge_versions > MAX_ENCODED_CHAT_BYTES then
        error('Knowledge baseline is invalid or exceeds the supported size limit.')
    end
    local saved = read_saved_state()
    saved = {
        version = SAVED_STATE_VERSION,
        enabled = saved and saved.enabled,
        game_date = game_date,
        chat_history = history,
        chat_notes = notes,
        knowledge_versions = knowledge_versions ~= '' and knowledge_versions or nil,
        newest_processed_urgent_announcement_id = newest_processed_urgent_announcement_id,
        newest_processed_mundane_announcement_id = newest_processed_mundane_announcement_id,
    }
    dfhack.persistent.saveSiteData(CHAT_STATE_KEY, saved)
    return 'true'
end

-- Reads the saved table without validating the chat data, so that the
-- recovery commands work on state that load_chat_state rejects. Returns nil if
-- nothing is saved or the data cannot be parsed.
local function read_saved_state_leniently()
    local raw = dfhack.persistent.getSiteDataString(CHAT_STATE_KEY)
    if not raw then return nil end
    local ok, state = pcall(json.decode, raw)
    if not ok or type(state) ~= 'table' then return nil, raw end
    return state, raw
end

local function describe_size(bytes)
    return ('%.1f KiB'):format(bytes / 1024)
end

-- Returns a one-line summary of stored chat data sizes.
local function chat_data_summary()
    require_chat_site()
    local state, raw = read_saved_state_leniently()
    if not raw then return 'No chat history or chat notes are saved.' end
    if not state then
        return ('Saved chat data is unreadable (%s).'):format(describe_size(#raw))
    end
    if state.version == 3 or state.version == SAVED_STATE_VERSION then
        return ('Chat history: %s; chat notes: %s; knowledge baseline: %s.'):format(
            state.chat_history and describe_size(#state.chat_history) or 'none',
            state.chat_notes and describe_size(#state.chat_notes) or 'none',
            type(state.knowledge_versions) == 'string' and describe_size(#state.knowledge_versions)
                or state.knowledge_versions ~= nil and 'invalid' or 'none')
    end
    local combined = state.version == 1 and #raw
        or type(state.chat_history) == 'string' and #state.chat_history
    if not combined then return 'No chat history or chat notes are saved.' end
    return ('Chat history and notes: %s (stored together by an older version; saved '
        .. 'separately on the next save).'):format(describe_size(combined))
end

-- Deletes chat state and the plugin's enabled flag, but not the Persona.
local function clear_chat_data()
    require_chat_site()
    dfhack.persistent.deleteSiteData(CHAT_STATE_KEY)
    return 'Deleted all DFCompanion chat data.'
end

local function lifecycle_state()
    local map_loaded = dfhack.isMapLoaded()
        and dfhack.world.isFortressMode()
        and dfhack.isSiteLoaded()
    local name = ''
    if map_loaded then
        name = fortress_name()
    end
    local settings = map_loaded and load_settings() or nil
    local checkin = settings and settings.checkin
    return json.encode({
        world_loaded = dfhack.isWorldLoaded(),
        map_loaded = map_loaded,
        fortress_name = name,
        session_id = map_loaded and current_session() or nil,
        fortress_persona_id = settings and settings.persona_id or nil,
        checkin = checkin and {interval = checkin.interval, revision = checkin.revision,
            event_turns = checkin.event_turns == true,
            event_revision = checkin.event_revision or 0} or nil,
    })
end

local function script_enabled()
    local output = dfhack.run_command_silent('enable')
    local state = output:match('dfcompanion:%s+(%S+)')
    return tostring(state == 'on')
end

return {
    start_session = start_session,
    clear_session = clear_session,
    current_session = current_session,
    require_session = require_session,
    check_session = check_session,
    pause_for_ai_block = pause_for_ai_block,
    take_ai_block_pause_reason = take_ai_block_pause_reason,
    z_offset = z_offset,
    game_date = game_date,
    fortress_name = fortress_name,
    load_chat_state = load_chat_state,
    save_chat_state = save_chat_state,
    load_settings = load_settings,
    save_settings = save_settings,
    chat_data_summary = chat_data_summary,
    clear_chat_data = clear_chat_data,
    load_enabled_state = load_enabled_state,
    save_enabled_state = save_enabled_state,
    lifecycle_state = lifecycle_state,
    script_enabled = script_enabled,
}
