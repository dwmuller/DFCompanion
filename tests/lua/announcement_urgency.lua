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
}
local reports = setmetatable({}, {
    __len = function() return #entries end,
    __index = function(_, index) return entries[index + 1] end,
})
local env = setmetatable({
    df = {
        announcement_type = {[1] = 'CITIZEN_DEATH', [2] = 'CANCEL_JOB', [3] = 'COMBAT_BLOCK'},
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
local urgent = json.decode(module.next_urgent_announcements('10', ''))
local mundane = json.decode(module.next_mundane_announcements('10', ''))
assert(#urgent.reports == 1 and urgent.reports[1].id == 10)
assert(#mundane.reports == 1 and mundane.reports[1].id == 11)
assert(urgent.retention_gap == 'unknown' and urgent.oldest_retained_id == 10)
assert(json.decode(module.next_urgent_announcements('10', '9')).retention_gap == 'possible')
assert(json.decode(module.next_urgent_announcements('10', '10')).retention_gap == 'not_detected')
assert(json.decode(module.next_urgent_announcements('10', '99')).retention_gap == 'not_detected')
for index = #entries, 1, -1 do entries[index] = nil end
assert(json.decode(module.next_urgent_announcements('10', '10')).retention_gap == 'unknown')
print('Announcement urgency tests passed.')
