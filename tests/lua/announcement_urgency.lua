local root, installed_root = ...
assert(root)
local path = installed_root
    and installed_root .. '\\hack\\lua\\dfcompanion\\internal\\reports.lua'
    or root .. '\\lua\\dfcompanion\\internal\\reports.lua'
local json = require('json')
local entries = {
    {id = 10, type = 1, flags = {announcement = true}, year = 250, time = 0, text = 'Death'},
    {id = 11, type = 2, flags = {announcement = true}, year = 250, time = 1, text = 'Cancelled'},
    {id = 12, type = 3, flags = {announcement = false}, year = 250, time = 2, text = 'Combat detail'},
    {id = 13, type = 0, flags = {announcement = true}, year = 250, time = 3, text = 'DFCompanion: announcement forwarding enabled.'},
    {id = 14, type = 0, flags = {announcement = true}, year = 250, time = 4, text = 'DFCompanion: announcement forwarding disabled.'},
    {id = 15, type = 0, flags = {announcement = true}, year = 250, time = 5, text = 'Population reached a new peak.'},
}
local reports = setmetatable({}, {
    __len = function() return #entries end,
    __index = function(_, index) return entries[index + 1] end,
})
local env = setmetatable({
    df = {
        announcement_type = {REACHED_PEAK = 0, [0] = 'REACHED_PEAK', [1] = 'CITIZEN_DEATH', [2] = 'CANCEL_JOB', [3] = 'COMBAT_BLOCK'},
        global = {world = {status = {reports = reports}}},
    },
    require = function(name)
        if name == 'dfcompanion.internal.common' then
            return {json = json, text = function(value) return value end,
                format_date = function(year, tick) return ('%d-01-01:%d'):format(year, tick) end}
        end
        assert(name == 'utils')
        return {binsearch = function(vector, key, field)
            for index = 0, #vector - 1 do
                local value = vector[index][field]
                if value == key then return vector[index], true, index end
                if value > key then return nil, false, index end
            end
            return nil, false, #vector
        end}
    end,
}, {__index = _G})
local module = assert(loadfile(path, 't', env))()
assert(module.is_urgent_announcement(entries[1]))
assert(not module.is_urgent_announcement(entries[2]))
assert(not module.is_urgent_announcement(entries[3]))
assert(module.is_urgent_announcement(entries[4]) and module.is_urgent_announcement(entries[5]))
assert(not module.is_urgent_announcement(entries[6]))
assert(module.report_entry(entries[4]).type == 'DFCOMPANION_STATUS')
assert(module.latest_urgent_announcement_id() == '14')
local urgent = json.decode(module.next_urgent_announcements('10', ''))
local mundane = json.decode(module.next_mundane_announcements('10', ''))
assert(#urgent.reports == 3 and urgent.reports[1].id == 10 and urgent.reports[3].id == 14)
assert(#mundane.reports == 2 and mundane.reports[1].id == 11 and mundane.reports[2].id == 15)
assert(urgent.retention_gap == 'unknown' and urgent.oldest_retained_id == 10)
assert(json.decode(module.next_urgent_announcements('10', '9')).retention_gap == 'possible')
assert(json.decode(module.next_urgent_announcements('10', '10')).retention_gap == 'not_detected')
assert(json.decode(module.next_urgent_announcements('10', '99')).retention_gap == 'not_detected')
local recent = module.poll_urgent_announcements('')
assert(#recent.ids == 3 and recent.ids[1] == 10 and recent.ids[3] == 14)
assert(recent.last_scanned_id == 15 and not recent.has_more)
local forward = module.poll_urgent_announcements('10')
assert(#forward.ids == 2 and forward.ids[1] == 13 and forward.ids[2] == 14)
assert(forward.last_scanned_id == 15 and not forward.has_more and not forward.retention_gap)
assert(module.poll_urgent_announcements('9').retention_gap)
assert(not pcall(module.poll_urgent_announcements, '-1'))

for i = 16, 320 do
    table.insert(entries, {id = i, type = 2, flags = {announcement = true},
        year = 250, time = i, text = 'Cancelled'})
end
local bounded = module.poll_urgent_announcements('15')
assert(#bounded.ids == 0 and bounded.last_scanned_id == 271 and bounded.has_more)
local remainder = module.poll_urgent_announcements(tostring(bounded.last_scanned_id))
assert(remainder.last_scanned_id == 320 and not remainder.has_more)
for i = #entries, 7, -1 do entries[i] = nil end
local facade_env
facade_env = {
    mkmodule = function() return setmetatable({}, {__index = facade_env}) end,
    reqscript = function() return {} end,
    require = function(name)
        if name == 'dfcompanion.internal.reports' then return module end
        if name == 'dfcompanion.internal.lifecycle' then
            return setmetatable({require_session = function(session)
                assert(session == 'current')
            end}, {__index = function() return function() end end})
        end
        return setmetatable({}, {__index = function() return function() end end})
    end,
}
local facade_path = installed_root
    and installed_root .. '\\hack\\lua\\rpc\\dfcompanion.lua'
    or root .. '\\lua\\rpc\\dfcompanion.lua'
local facade = assert(loadfile(facade_path, 't',
    setmetatable(facade_env, {__index = _G})))()
assert(facade.latest_urgent_announcement_id('current') == '14')
assert(not pcall(facade.latest_urgent_announcement_id, 'stale'))
assert(facade.latest_urgent_announcement_id('current') == '14')
for index = #entries, 1, -1 do entries[index] = nil end
assert(module.latest_urgent_announcement_id() == '')
assert(json.decode(module.next_urgent_announcements('10', '10')).retention_gap == 'unknown')
print('Announcement urgency tests passed.')
