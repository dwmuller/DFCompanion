--@ module = true

--[====[
dfcompanion
===========

Tags: fort | interface

Provides the local DFHack bridge used by the DFCompanion application.

Usage
-----

    dfcompanion status
    dfcompanion clear-all

The status command reports the sizes of saved chat history and notes.
The clear-all recovery command deletes saved chat data after confirmation;
fortress settings are preserved. Stop DFCompanion before clearing data.
]====]

local lifecycle = reqscript('internal/dfcompanion/lifecycle')
local eventful = require('plugins.eventful')
local MESSAGE_PREFIX = 'DFCompanion:'

-- Invalidate callbacks left by an older, push-based version on script reload.
local scheduler = dfhack.dfcompanion_scheduled_events
if scheduler then
    scheduler.generation = (scheduler.generation or 0) + 1
    scheduler.events = {}
    scheduler.retry = nil
end
eventful.onReport.dfcompanion = nil
dfhack.onStateChange.dfcompanion = nil

dfhack.onStateChange.dfcompanion_lifecycle = function(state)
    if state == SC_MAP_UNLOADED then
        lifecycle.clear_session()
    elseif state == SC_MAP_LOADED then
        lifecycle.start_session()
    elseif state == SC_PAUSED then
        local reason = lifecycle.take_ai_block_pause_reason()
        if reason ~= '' then
            local detail = tostring(reason):gsub('%[', '[['):gsub('%]', ']]')
            dfhack.printerr(MESSAGE_PREFIX .. ' paused the game because AI processing is blocked. ' ..
                detail .. ' Review the DFCompanion warning, then resume AI processing when ready.')
        end
    end
end

-- Work around limitations in the RPC system, which uses require() instead of
-- reqscript().
package.loaded['rpc.dfcompanion'] = reqscript('internal/dfcompanion/rpc.dfcompanion')

if dfhack_flags.module then return end

local args = {...}
if args[1] == 'status' or #args == 0 then
    print('DFCompanion bridge is available.')
    if dfhack.world.isFortressMode() and dfhack.isSiteLoaded() then
        print(lifecycle.chat_data_summary())
    end
elseif args[1] == 'clear-all' then
    if not dfhack.world.isFortressMode() or not dfhack.isSiteLoaded() then
        qerror('DFCompanion requires a loaded fortress site.')
    end
    local session = lifecycle.current_session()
    require('gui.dialogs').showYesNoPrompt('Clear DFCompanion data?',
        'Permanently delete ALL DFCompanion chat data?\n\n' ..
        'This operation cannot be undone.\n' ..
        'Stop DFCompanion first to prevent its in-memory data from being saved again.',
        COLOR_LIGHTRED, function()
            local ok, result = pcall(function()
                lifecycle.require_session(session)
                return lifecycle.clear_chat_data()
            end)
            if not ok then
                dfhack.printerr(MESSAGE_PREFIX .. ' could not clear site data: ' .. tostring(result))
                return
            end
            print(result)
            print('Restart DFCompanion (or reload the fortress) to use the cleared data.')
        end)
else
    qerror('Usage: dfcompanion [status|clear-all]')
end
