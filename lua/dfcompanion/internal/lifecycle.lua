local common = require('dfcompanion.internal.common')
local json = common.json
local ui_z = common.ui_z
local z_offset = common.z_offset

local ai_block_pause_reason
dfhack.dfcompanion_session_state = dfhack.dfcompanion_session_state
    or {rng = dfhack.random.new()}
local session_state = dfhack.dfcompanion_session_state
local CHAT_STATE_KEY = 'dfcompanion/chat'
local FORTRESS_PERSONA_KEY = 'dfcompanion/persona'
local CHECKIN_STATE_KEY = 'dfcompanion/checkin'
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

local function fortress_persona_id()
    local raw = dfhack.persistent.getSiteDataString(FORTRESS_PERSONA_KEY)
    if not raw then return nil end
    local ok, state = pcall(json.decode, raw)
    if not ok or type(state) ~= 'table' or state.version ~= 1
        or type(state.persona_id) ~= 'string' or state.persona_id == '' then
        return INVALID_PERSONA_ID
    end
    if #state.persona_id > 128 or state.persona_id:find('%c') then
        return INVALID_PERSONA_ID
    end
    return state.persona_id
end

local function save_fortress_persona(expected_session, persona_id)
    require_session(expected_session)
    if type(persona_id) ~= 'string' or #persona_id > 128
        or persona_id:find('%c') then
        error('Fortress Persona ID is invalid.')
    end
    if persona_id == '' then
        dfhack.persistent.deleteSiteData(FORTRESS_PERSONA_KEY)
    else
        dfhack.persistent.saveSiteData(FORTRESS_PERSONA_KEY, {
            version = 1,
            persona_id = persona_id,
        })
    end
    return 'true'
end

local function validate_checkin_state(state)
    if type(state) ~= 'table' or state.version ~= 1
        or type(state.revision) ~= 'number' or state.revision < 0
        or state.revision % 1 ~= 0 or state.revision > 2147483647 then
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

local function load_checkin_state()
    require_chat_site()
    local raw = dfhack.persistent.getSiteDataString(CHECKIN_STATE_KEY)
    if not raw then return {version = 1, revision = 0} end
    local state = json.decode(raw)
    validate_checkin_state(state)
    return state
end

local function save_checkin_state(state)
    require_chat_site()
    validate_checkin_state(state)
    dfhack.persistent.saveSiteData(CHECKIN_STATE_KEY, state)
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

-- Deletes saved chat data. `what` is 'history', 'notes' or 'all' (chat state
-- and the plugin's enabled flag, but not the fortress Persona selection).
-- Returns a message. State
-- saved together by older versions cannot be cleared selectively.
local function clear_chat_data(what)
    require_chat_site()
    if what == 'all' then
        dfhack.persistent.deleteSiteData(CHAT_STATE_KEY)
        return 'Deleted all DFCompanion chat data.'
    end
    if what ~= 'history' and what ~= 'notes' then
        error('Unknown chat data: ' .. tostring(what))
    end
    local state = read_saved_state_leniently()
    if not state then
        if dfhack.persistent.getSiteDataString(CHAT_STATE_KEY) then
            error('Saved data is unreadable; use "dfcompanion clear-all".')
        end
        return 'Nothing to clear.'
    end
    if state.version ~= SAVED_STATE_VERSION and state.version ~= 3 then
        error('Chat history and notes are stored together or use an unsupported format ' ..
            'and cannot be cleared separately. Let DFCompanion save once to separate them, ' ..
            'or use "dfcompanion clear-all" to delete all saved chat data.')
    end
    if what == 'history' then state.chat_history = nil else state.chat_notes = nil end
    if not state.chat_history and not state.chat_notes and not state.knowledge_versions then
        state.game_date = nil
    end
    dfhack.persistent.saveSiteData(CHAT_STATE_KEY, state)
    return 'Cleared chat ' .. what .. '.'
end

local function lifecycle_state()
    local map_loaded = dfhack.isMapLoaded()
        and dfhack.world.isFortressMode()
        and dfhack.isSiteLoaded()
    local name = ''
    if map_loaded then
        name = fortress_name()
    end
    local checkin = map_loaded and load_checkin_state() or nil
    return json.encode({
        world_loaded = dfhack.isWorldLoaded(),
        map_loaded = map_loaded,
        fortress_name = name,
        session_id = map_loaded and current_session() or nil,
        fortress_persona_id = map_loaded and fortress_persona_id() or nil,
        checkin = checkin and {interval = checkin.interval, revision = checkin.revision} or nil,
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
    save_fortress_persona = save_fortress_persona,
    load_checkin_state = load_checkin_state,
    save_checkin_state = save_checkin_state,
    chat_data_summary = chat_data_summary,
    clear_chat_data = clear_chat_data,
    load_enabled_state = load_enabled_state,
    save_enabled_state = save_enabled_state,
    lifecycle_state = lifecycle_state,
    script_enabled = script_enabled,
}
