--@ enable = true
--@ module = true

--[====[
dfcompanion
===========

Tags: fort | interface

Command: "dfcompanion"

    Connects Dwarf Fortress to the local DFCompanion service.

Forwards urgent announcement IDs and lifecycle changes over localhost, while
the service uses a separate RPC module to inspect fortress state. If event
delivery fails, DFCompanion pauses the game and retains the failed event for
retry.

Usage
-----

    enable dfcompanion
    disable dfcompanion
    dfcompanion
    dfcompanion status
    dfcompanion clear-all

With no arguments, ``dfcompanion`` is the same as ``dfcompanion status``: it
reports whether forwarding is enabled and the stored sizes of the saved chat
history and chat notes.

The ``clear-all`` command is a recovery tool for a fortress whose saved chat data
cannot be restored (for example, because it exceeds a size limit):

It deletes DFCompanion's saved chat data and enabled/disabled setting for the
fortress. It does not change the fortress Persona selection.

This command requires confirmation and cannot be undone. Stop DFCompanion before
clearing so that it does not write its in-memory copy back, then restart it after
clearing.
]====]

local json = require('json')
local luasocket = require('plugins.luasocket')
local eventful = require('plugins.eventful')
local rpc = require('rpc.dfcompanion')
local lifecycle = require('dfcompanion.internal.lifecycle')
local reports = require('dfcompanion.internal.reports')

local COMPANION_HOST = '127.0.0.1'
local COMPANION_PORT = 3000
local RESPONSE_TIMEOUT_SECONDS = 3
local SESSION_HEADER = 'x-dfcompanion-session'
local NO_SESSION = 'none'
local SESSION_MISMATCH = 'session_mismatch'
local SESSION_RETRY_FRAMES = 30
local MAX_SESSION_RETRIES = 10
local STATE_KEY = 'dfcompanion'
local CHECKIN_NAME = 'periodic-checkin'
local TICKS_PER_DAY = 1200
local TICKS_PER_YEAR = 403200
local CHECKIN_RETRY_FRAMES = 300
-- Prefix for messages written to the DFHack log.
local MESSAGE_PREFIX = 'DFCompanion:'

pending_event = pending_event or nil
local site_state_loaded = false
local on_companion_contact

local function http_post(path, body)
    local session = lifecycle.current_session() or NO_SESSION
    local client = luasocket.tcp:connect(COMPANION_HOST, COMPANION_PORT)
    local ok, status_code, decoded = pcall(function()
        -- DFHack's socket timeout uses milliseconds on Windows, seconds elsewhere.
        local timeout = dfhack.getOSType() == 'windows'
            and RESPONSE_TIMEOUT_SECONDS * 1000 or RESPONSE_TIMEOUT_SECONDS
        client:setTimeout(timeout, 0)
        client:setBlocking()

        local request = table.concat({
            'POST ' .. path .. ' HTTP/1.1',
            'Host: 127.0.0.1:3000',
            'Content-Type: application/json',
            SESSION_HEADER .. ': ' .. session,
            'Content-Length: ' .. #body,
            'Connection: close',
            '',
            body,
        }, '\r\n')
        client:send(request)

        local status_line = client:receive('*l')
        if not status_line then
            error('DFCompanion closed the connection or timed out before returning an HTTP status line.')
        end
        status_line = status_line:gsub('\r$', '')
        local response_status = tonumber(status_line:match('^HTTP/%d+%.%d+ (%d+)'))
        if not response_status then
            error('Unrecognized response from DFCompanion: ' .. status_line)
        end

        local content_length = 0
        local response_session
        while true do
            local line = client:receive('*l')
            if not line then
                error('Connection closed while reading the HTTP response headers.')
            end
            line = line:gsub('\r$', '')
            if line == '' then
                break
            end
            local name, value = line:match('^([^:]+):%s*(.*)$')
            if name and name:lower() == 'content-length' then
                content_length = tonumber(value) or 0
            elseif name and name:lower() == SESSION_HEADER then
                response_session = value
            end
        end

        local response_body = {}
        for i = 1, content_length do
            local byte = client:receive(1)
            if not byte then
                error('Connection closed or timed out while reading the HTTP response body.')
            end
            response_body[i] = byte
        end

        local response = json.decode(table.concat(response_body))
        if not response_session then
            error('DFCompanion did not return a fortress session header.')
        end
        if response_session ~= session then
            response.status = SESSION_MISMATCH
        end
        return response_status, response
    end)
    local close_ok, close_error = pcall(function() client:close() end)
    if not ok then
        error(status_code)
    end
    if not close_ok then
        error(close_error)
    end
    return status_code, decoded
end

-- Sends one event; raises an error describing the failure if DFCompanion does
-- not accept it.
local function submit_event(event)
    local ok, status_code, result = pcall(http_post, '/api/plugin/urgent-announcement',
        json.encode(event, {pretty = false}))
    if not ok then
        error('Could not submit an event to DFCompanion: ' .. tostring(status_code), 0)
    end
    if not result or type(result.status) ~= 'string' then
        error('DFCompanion returned an invalid response (HTTP ' .. tostring(status_code) .. ').', 0)
    end
    if result.status ~= SESSION_MISMATCH then on_companion_contact() end
    if result.status ~= 'accepted' then
        error('DFCompanion did not accept an event (HTTP ' .. tostring(status_code) .. ', ' ..
            result.status .. '): ' ..
            tostring(result.message), 0)
    end
end

-- Reports the game's loading state to DFCompanion. Raises an error on failure;
-- the caller decides whether that is worth surfacing.
local function submit_lifecycle(payload)
    local ok, status_code, result = pcall(http_post, '/api/plugin/lifecycle', payload)
    if not ok then
        error('Could not report game state to DFCompanion: ' .. tostring(status_code), 0)
    end
    if not result or type(result.status) ~= 'string' then
        error('DFCompanion returned an invalid lifecycle response (HTTP ' .. tostring(status_code) .. ').', 0)
    end
    if result.status ~= SESSION_MISMATCH then on_companion_contact() end
    if result.status ~= 'accepted' then
        error('DFCompanion did not accept game state (HTTP ' .. tostring(status_code) .. ', ' ..
            result.status .. '): ' ..
            tostring(result.message), 0)
    end
end

-- Named game-time timers are invalidated on script reload and fortress unload.
dfhack.dfcompanion_scheduled_events = dfhack.dfcompanion_scheduled_events or {}
local scheduler = dfhack.dfcompanion_scheduled_events
scheduler.generation = (scheduler.generation or 0) + 1
scheduler.events = {}
scheduler.retry = nil

local function game_tick()
    return df.global.cur_year * TICKS_PER_YEAR + df.global.cur_year_tick
end

local function cancel_game_event(name)
    local event = scheduler.events[name]
    scheduler.events[name] = nil
    if event and event.timer then dfhack.timeout_active(event.timer, nil) end
end

-- The deadline is measured in calendar ticks; chunking keeps DFHack's native
-- timer arithmetic bounded and also accommodates deadlines restored from saves.
local function schedule_game_event(name, deadline, interval, callback)
    cancel_game_event(name)
    local event = {deadline = deadline, interval = interval, callback = callback}
    scheduler.events[name] = event
    local function arm()
        local delay = math.max(1, math.min(TICKS_PER_DAY, event.deadline - game_tick()))
        event.timer = dfhack.timeout(delay, 'ticks', function()
            if scheduler.events[name] ~= event then return end
            event.timer = nil
            local now = game_tick()
            if now < event.deadline then
                arm()
                return
            end
            if event.interval then
                event.deadline = event.deadline
                    + (math.floor((now - event.deadline) / event.interval) + 1) * event.interval
                arm()
            else
                scheduler.events[name] = nil
            end
            event.callback(now, event.deadline)
        end)
        if not event.timer then
            scheduler.events[name] = nil
            error('Could not schedule game-time event ' .. name .. '.')
        end
    end
    arm()
end

local retry_checkin
local function schedule_checkin_retry(session, revision)
    if scheduler.retry then return end
    local generation = scheduler.generation
    local timer
    timer = dfhack.timeout(CHECKIN_RETRY_FRAMES, 'frames', function()
        if scheduler.generation ~= generation or scheduler.retry ~= timer then return end
        scheduler.retry = nil
        if lifecycle.current_session() == session then retry_checkin(session, revision) end
    end)
    if not timer then error('Could not schedule check-in delivery retry.') end
    scheduler.retry = timer
end

retry_checkin = function(session, revision)
    if lifecycle.current_session() ~= session then return end
    local state = lifecycle.load_settings(session).checkin
    if state.revision ~= revision or not state.interval or not state.pending_date then return end
    local ok, status, result = pcall(http_post, '/api/plugin/checkin', json.encode({
        date = state.pending_date,
        tick = state.pending_tick,
        revision = state.revision,
    }, {pretty = false}))
    if ok and result and result.status == 'accepted' then
        state.pending_date = nil
        state.pending_tick = nil
        lifecycle.save_settings(session, nil, state)
        return
    end
    dfhack.printerr(MESSAGE_PREFIX .. ' could not deliver a check-in; retrying: '
        .. tostring(ok and (result and result.message or status) or status))
    schedule_checkin_retry(session, revision)
end

local function restore_checkin_schedule(session, state)
    cancel_game_event(CHECKIN_NAME)
    scheduler.retry = nil
    session = session or lifecycle.current_session()
    state = state or lifecycle.load_settings(session).checkin
    if not state.interval then return end
    local revision = state.revision
    schedule_game_event(CHECKIN_NAME, state.next_due, state.interval, function(now, next_due)
        if lifecycle.current_session() ~= session then return end
        local current = lifecycle.load_settings(session).checkin
        if current.revision ~= revision or not current.interval then return end
        current.next_due = next_due
        current.pending_date = rpc.game_date()
        current.pending_tick = now
        lifecycle.save_settings(session, nil, current)
        retry_checkin(session, revision)
    end)
    if state.pending_date then retry_checkin(session, revision) end
end

function saveFortressSettings(expected_session, persona_id, event_turns, periodic_turns)
    lifecycle.require_session(expected_session)
    if type(persona_id) ~= 'string'
        or (event_turns ~= 'true' and event_turns ~= 'false')
        or (periodic_turns ~= 'true' and periodic_turns ~= 'false') then
        error('Invalid fortress settings.')
    end
    local settings = lifecycle.load_settings(expected_session)
    local previous = settings.checkin
    local state = {}
    for key, value in pairs(previous) do state[key] = value end
    local enabled = event_turns == 'true'
    local interval = periodic_turns == 'true' and (state.interval or 1200) or nil
    local interval_changed = state.interval ~= interval
    if (state.event_turns == true) ~= enabled then
        if (state.event_revision or 0) >= 2147483647 then error('Announcement setting revision exhausted.') end
        state.event_turns = enabled
        state.event_revision = (state.event_revision or 0) + 1
    end
    if interval_changed then
        if state.revision >= 2147483647 then error('Check-in revision exhausted.') end
        state.revision = state.revision + 1
        state.interval = interval
        state.next_due = interval and (game_tick() + interval) or nil
        state.pending_date = nil
        state.pending_tick = nil
    end

    -- Arm the new timer before committing, so a scheduling failure cannot
    -- leave a partially saved form. DFHack runs this call without yielding.
    local ok, err = pcall(function()
        if interval_changed then restore_checkin_schedule(expected_session, state) end
        lifecycle.save_settings(expected_session, persona_id, state)
    end)
    if not ok then
        if interval_changed then
            local restored, restore_error = pcall(restore_checkin_schedule, expected_session, previous)
            if not restored then
                error('Could not restore the previous check-in schedule: ' .. tostring(restore_error)
                    .. '; original error: ' .. tostring(err))
            end
        end
        error(err)
    end
    return json.encode({interval = state.interval, revision = state.revision,
        event_turns = state.event_turns == true, event_revision = state.event_revision or 0}, {pretty = false})
end

function setCheckinInterval(expected_session, interval)
    lifecycle.require_session(expected_session)
    if interval == '' then
        interval = nil
    else
        interval = tonumber(interval)
        if not interval or interval < 1 or interval % 1 ~= 0 or interval > 2147483647 then
            error('Check-in interval must be a positive number of game ticks.')
        end
    end
    local state = lifecycle.load_settings(expected_session).checkin
    if state.interval ~= interval then
        if state.revision >= 2147483647 then error('Check-in revision exhausted.') end
        local previous = state
        state = {
            version = 1,
            revision = state.revision + 1,
            interval = interval,
            next_due = interval and (game_tick() + interval) or nil,
            event_turns = state.event_turns == true,
            event_revision = state.event_revision or 0,
        }
        lifecycle.save_settings(expected_session, nil, state)
        local ok, err = pcall(restore_checkin_schedule)
        if not ok then
            lifecycle.save_settings(expected_session, nil, previous)
            local restored, restore_error = pcall(restore_checkin_schedule)
            if not restored then
                error('Could not restore the previous check-in schedule: ' .. tostring(restore_error)
                    .. '; original error: ' .. tostring(err))
            end
            error(err)
        end
    end
    return json.encode({interval = state.interval, revision = state.revision,
        event_turns = state.event_turns == true, event_revision = state.event_revision or 0}, {pretty = false})
end

function setCheckinEventTurns(expected_session, enabled)
    lifecycle.require_session(expected_session)
    if enabled ~= 'true' and enabled ~= 'false' then error('Invalid urgent announcement setting.') end
    local state = lifecycle.load_settings(expected_session).checkin
    enabled = enabled == 'true'
    if (state.event_turns == true) ~= enabled then
        if (state.event_revision or 0) >= 2147483647 then error('Announcement setting revision exhausted.') end
        state.event_turns = enabled
        state.event_revision = (state.event_revision or 0) + 1
        lifecycle.save_settings(expected_session, nil, state)
    end
    return json.encode({interval = state.interval, revision = state.revision,
        event_turns = state.event_turns == true, event_revision = state.event_revision or 0}, {pretty = false})
end
local function is_session_mismatch(err)
    return tostring(err):find(SESSION_MISMATCH, 1, true) ~= nil
end

local function status_event(is_enabled)
    local flags = df.announcement_flags:new()
    flags.D_DISPLAY = true
    flags.ALERT = true
    local ok, index = pcall(dfhack.gui.makeAnnouncement,
        df.announcement_type.REACHED_PEAK, flags,
        {x = 0, y = 0, z = 0}, reports.companion_status_text(is_enabled))
    flags:delete()
    if not ok then error(index, 0) end
    if index < 0 then error('Could not create the plugin status announcement.') end
    local report = df.global.world.status.reports[index]
    if not report then error('Created plugin status announcement is unavailable.') end
    return {id = report.id}
end

-- Like submit_event for a status message, but only logs a failure: it must not
-- pause the game or retain a pending event.
local status_retry_timer
local status_retry_count = 0

local function send_status(event, is_enabled)
    local ok, err = pcall(submit_event, event)
    if not ok then
        dfhack.printerr(MESSAGE_PREFIX .. ' could not announce the plugin state: ' .. tostring(err))
        if is_session_mismatch(err) and not status_retry_timer
            and status_retry_count < MAX_SESSION_RETRIES then
            status_retry_count = status_retry_count + 1
            local session = lifecycle.current_session()
            local timer
            timer = dfhack.timeout(SESSION_RETRY_FRAMES, 'frames', function()
                if status_retry_timer ~= timer then return end
                status_retry_timer = nil
                if lifecycle.current_session() == session and enabled == is_enabled then
                    send_status(event, is_enabled)
                end
            end)
            status_retry_timer = timer
            if not timer then
                dfhack.printerr(MESSAGE_PREFIX .. ' could not schedule the plugin state retry.')
            end
        end
    else
        status_retry_count = 0
    end
end

local function announce_status(is_enabled)
    local ok, event = pcall(status_event, is_enabled)
    if not ok then
        dfhack.printerr(MESSAGE_PREFIX .. ' could not create the plugin status announcement: ' .. tostring(event))
        return
    end
    send_status(event, is_enabled)
end

local function disable()
    local announce = false
    if dfhack.world.isFortressMode() and dfhack.isSiteLoaded() then
        announce = enabled ~= false
        lifecycle.save_enabled_state(false)
        enabled = false
    else
        enabled = nil
    end
    pending_event = nil
    dfhack.onStateChange[STATE_KEY] = nil
    eventful.onReport[STATE_KEY] = nil
    print('DFCompanion Lua script disabled.')
    if announce then announce_status(false) end
end

-- Pauses the game and notifies the player with a one-line alert badge.
-- Unpausing is enough to retry. Forwarding stays enabled: if the problem
-- persists, the next unpause pauses the game again. Modal popups are avoided
-- because opening one from a DF state/report callback can block game input.
local function report_failure(err, event)
    if event then
        if event.id and pending_event and pending_event.id then
            event.id = math.max(event.id, pending_event.id)
        end
        pending_event = event
    end
    -- Drop the "Could not submit" wrapper, source file prefixes and C++ exception
    -- boilerplate so the popup shows just the cause.
    local detail = tostring(err):gsub('^Could not submit an event to DFCompanion:%s*', '')
        :gsub('[^%s]*%.lua:%d+:%s*', ''):gsub('^.-C%+%+ exception:%s*', '')
    dfhack.world.SetPauseState(true)
    dfhack.printerr(MESSAGE_PREFIX .. ' could not send an event; game paused. ' ..
        detail .. ' Start or fix the service and unpause, or run "disable dfcompanion".')
end

-- Retries the report that caused the service-outage pause once the player
-- unpauses. If the service is still unavailable, report_failure pauses again.
local retry_pending_event
local event_retry_timer
local event_retry_count = 0

local function schedule_event_retry()
    if event_retry_timer then return end
    if event_retry_count >= MAX_SESSION_RETRIES then
        dfhack.printerr(MESSAGE_PREFIX .. ' could not synchronize the fortress session; unpause to retry.')
        return
    end
    event_retry_count = event_retry_count + 1
    local session = lifecycle.current_session()
    local timer
    timer = dfhack.timeout(SESSION_RETRY_FRAMES, 'frames', function()
        if event_retry_timer ~= timer then return end
        event_retry_timer = nil
        if lifecycle.current_session() == session then retry_pending_event() end
    end)
    event_retry_timer = timer
    if not timer then
        dfhack.printerr(MESSAGE_PREFIX .. ' could not schedule the event retry; unpause to retry.')
    end
end

retry_pending_event = function()
    if enabled == false or not pending_event then
        return
    end
    local event = pending_event
    local ok, err = pcall(submit_event, event)
    if not ok then
        if is_session_mismatch(err) then
            schedule_event_retry()
        else
            report_failure(err, event)
        end
        return
    end
    pending_event = nil
    event_retry_count = 0
    dfhack.printerr(MESSAGE_PREFIX .. ' resumed event forwarding.')
end

local function report_ai_block_pause(reason)
    local detail = tostring(reason):gsub('%[', '[['):gsub('%]', ']]')
    dfhack.printerr(MESSAGE_PREFIX .. ' paused the game because AI processing is blocked. ' ..
        detail .. ' Review the DFCompanion warning, then resume AI processing when ready.')
end

-- Reports the game's loading state to DFCompanion so it can gate fort queries.
-- Registered at load, independent of the enable/disable toggle: the companion
-- needs this state even when event forwarding is off. A failure is logged only;
-- the companion also polls for state, so a missed push is not fatal.
local LIFECYCLE_KEY = 'dfcompanion_lifecycle'

local lifecycle_retry_timer
local lifecycle_retry_count = 0

local function push_lifecycle_state()
    local ok, err = pcall(function() submit_lifecycle(lifecycle.lifecycle_state()) end)
    if not ok then
        dfhack.printerr(MESSAGE_PREFIX .. ' could not report game state: ' .. tostring(err))
        if is_session_mismatch(err) and not lifecycle_retry_timer
            and lifecycle_retry_count < MAX_SESSION_RETRIES then
            lifecycle_retry_count = lifecycle_retry_count + 1
            local session = lifecycle.current_session()
            local timer
            timer = dfhack.timeout(SESSION_RETRY_FRAMES, 'frames', function()
                if lifecycle_retry_timer ~= timer then return end
                lifecycle_retry_timer = nil
                if lifecycle.current_session() == session then push_lifecycle_state() end
            end)
            lifecycle_retry_timer = timer
            if not timer then
                dfhack.printerr(MESSAGE_PREFIX .. ' could not schedule the game state retry.')
            end
        end
    else
        lifecycle_retry_count = 0
    end
end

local function on_state_change(state)
    if state == SC_PAUSED then
        local reason = rpc.take_ai_block_pause_reason()
        if reason ~= '' then
            report_ai_block_pause(reason)
        end
    elseif state == SC_UNPAUSED then
        retry_pending_event()
    end
end

local function push_urgent_announcement(report_id)
    local event = {id = report_id}
    local ok, err = pcall(submit_event, event)
    if ok then
        if pending_event and pending_event.id and pending_event.id <= report_id then
            pending_event = nil
            event_retry_count = 0
        end
    else
        if is_session_mismatch(err) then
            event_retry_count = 0
            report_failure(err, event)
            schedule_event_retry()
        elseif enabled == nil then
            dfhack.printerr(MESSAGE_PREFIX .. ' could not send an event while unconfigured: ' .. tostring(err))
        else
            report_failure(err, event)
        end
    end
end

local function on_report(report_id)
    if not dfhack.world.isFortressMode() or not dfhack.isSiteLoaded() then
        return
    end
    local report = df.report.find(report_id)
    -- Status announcements are submitted directly, including while disabled.
    if not report or reports.is_companion_status(report)
        or not reports.is_urgent_announcement(report) then
        return
    end
    push_urgent_announcement(report_id)
end

local function catch_up_urgent_announcements()
    local id = tonumber(reports.latest_urgent_announcement_id())
    if id then push_urgent_announcement(id) end
end

local function start_forwarding()
    eventful.enableEvent(eventful.eventType.REPORT, 1)
    eventful.onReport[STATE_KEY] = on_report
    dfhack.onStateChange[STATE_KEY] = on_state_change
end

on_companion_contact = function()
    if enabled ~= nil or not site_state_loaded
        or not dfhack.world.isFortressMode() or not dfhack.isSiteLoaded() then
        return
    end
    lifecycle.save_enabled_state(true)
    enabled = true
    announce_status(true)
end

function onCompanionContact()
    on_companion_contact()
end

local function clear_companion_data()
    local result = lifecycle.clear_chat_data()
    pending_event = nil
    enabled = nil
    site_state_loaded = true
    start_forwarding()
    return result
end

local function restore_enabled_state()
    if not dfhack.world.isFortressMode() or not dfhack.isSiteLoaded() then
        return
    end
    local ok, result = pcall(function()
        local restored = lifecycle.load_enabled_state()
        if restored ~= nil then lifecycle.save_enabled_state(restored) end
        return restored
    end)
    if not ok then
        dfhack.printerr(MESSAGE_PREFIX .. ' could not restore enabled state: ' .. tostring(result))
        return
    end
    site_state_loaded = true
    enabled = result
    if enabled == false then
        announce_status(false)
    else
        start_forwarding()
        if enabled then announce_status(true) end
    end
end

local function on_lifecycle_change(state)
    if state == SC_MAP_UNLOADED then
        cancel_game_event(CHECKIN_NAME)
        scheduler.retry = nil
        lifecycle.clear_session()
        event_retry_timer = nil
        lifecycle_retry_timer = nil
        status_retry_timer = nil
        event_retry_count = 0
        lifecycle_retry_count = 0
        status_retry_count = 0
        if pending_event then
            dfhack.printerr(MESSAGE_PREFIX .. ' discarded an undelivered event on fortress unload.')
        end
        enabled = nil
        site_state_loaded = false
        pending_event = nil
        dfhack.onStateChange[STATE_KEY] = nil
        eventful.onReport[STATE_KEY] = nil
    elseif state == SC_MAP_LOADED then
        lifecycle.start_session()
        event_retry_count = 0
        lifecycle_retry_count = 0
        restore_enabled_state()
        local ok, err = pcall(restore_checkin_schedule)
        if not ok then
            dfhack.printerr(MESSAGE_PREFIX .. ' could not restore check-in schedule: ' .. tostring(err))
        end
    end
    if state == SC_WORLD_LOADED or state == SC_WORLD_UNLOADED
        or state == SC_MAP_LOADED or state == SC_MAP_UNLOADED then
        push_lifecycle_state()
    end
end

dfhack.onStateChange[LIFECYCLE_KEY] = on_lifecycle_change

local function enable()
    if not dfhack.world.isFortressMode() or not dfhack.isSiteLoaded() then
        qerror('DFCompanion requires a loaded fortress site.')
    end

    if not enabled then
        lifecycle.save_enabled_state(true)
        enabled = true
        site_state_loaded = true
        start_forwarding()

        local created, event = pcall(status_event, true)
        if not created then
            report_failure(event)
            catch_up_urgent_announcements()
            return
        end
        local ok, err = pcall(submit_event, event)
        if not ok then
            report_failure(err, event)
            return
        end
        print('DFCompanion Lua script enabled.')
    else
        print('DFCompanion Lua script is already enabled.')
    end
end

function isEnabled()
    return enabled == true
end

if dfhack.world.isFortressMode() and dfhack.isSiteLoaded() then
    if enabled == nil then
        restore_enabled_state()
    else
        lifecycle.save_enabled_state(enabled)
        site_state_loaded = true
        if enabled then
            start_forwarding()
        else
            dfhack.onStateChange[STATE_KEY] = nil
            eventful.onReport[STATE_KEY] = nil
        end
    end
    local ok, err = pcall(restore_checkin_schedule)
    if not ok then
        dfhack.printerr(MESSAGE_PREFIX .. ' could not restore check-in schedule: ' .. tostring(err))
    end
else
    enabled = nil
    pending_event = nil
    dfhack.onStateChange[STATE_KEY] = nil
    eventful.onReport[STATE_KEY] = nil
end

if dfhack_flags.module then
    return
end

local args = {...}
if dfhack_flags and dfhack_flags.enable then
    if dfhack_flags.enable_state then
        enable()
    else
        disable()
    end
elseif args[1] == 'status' or #args == 0 then
    local state = enabled == nil and 'unconfigured' or (enabled and 'enabled' or 'disabled')
    print(('DFCompanion Lua script is %s.'):format(state))
    if dfhack.world.isFortressMode() and dfhack.isSiteLoaded() then
        print(lifecycle.chat_data_summary())
    end
elseif args[1] == 'enable' then
    enable()
elseif args[1] == 'disable' then
    disable()
elseif args[1] == 'clear-all' then
    if not dfhack.world.isFortressMode() or not dfhack.isSiteLoaded() then
        qerror('DFCompanion requires a loaded fortress site.')
    end
    local session = lifecycle.current_session()
    require('gui.dialogs').showYesNoPrompt('Clear DFCompanion data?',
        ('Permanently delete ALL DFCompanion chat data, including the enabled setting?\n\n' ..
        'This operation cannot be undone.\n' ..
        'Stop DFCompanion first to prevent its in-memory data from being saved again.'),
        COLOR_LIGHTRED, function()
            local ok, result = pcall(function()
                lifecycle.require_session(session)
                return clear_companion_data()
            end)
            if not ok then
                dfhack.printerr(MESSAGE_PREFIX .. ' could not clear site data: ' .. tostring(result))
                return
            end
            print(result)
            print('Restart DFCompanion (or reload the fortress) to use the cleared data.')
        end)
else
    qerror('Usage: dfcompanion [status] | enable dfcompanion | disable dfcompanion | ' ..
        'dfcompanion clear-all')
end
