local root = assert(...)
local path = root .. '\\lua\\scripts_modinstalled\\internal\\dfcompanion\\reports.lua'
local json = require('json')
local entries = {
    {id = 10, type = 1, flags = {announcement = true}, year = 250, time = 0, text = 'Death'},
    {id = 11, type = 2, flags = {announcement = true}, year = 250, time = 1, text = 'Cancelled'},
    {id = 12, type = 3, flags = {announcement = false}, year = 250, time = 2, text = 'Combat detail'},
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
    reqscript = function(name)
        assert(name == 'internal/dfcompanion/common')
        -- Mirrors the output shape of common.format_date; no assertion depends
        -- on the exact value.
        return {json = json, text = function(value) return value end,
            format_date = function(year, tick)
                return ('%05d-01-01F%02d:%02d:00'):format(year, math.floor(tick / 60), tick % 60)
            end}
    end,
    require = function(name)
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
local module = env
assert(loadfile(path, 't', env))()
local urgent = json.decode(module.next_urgent_announcements('10', ''))
local mundane = json.decode(module.next_mundane_announcements('10', ''))
assert(#urgent.reports == 1 and urgent.reports[1].id == 10)
assert(urgent.reports[1].type == 'CITIZEN_DEATH')
assert(#mundane.reports == 2 and mundane.reports[1].id == 11 and mundane.reports[2].id == 15)
assert(mundane.reports[2].type == 'REACHED_PEAK')
assert(urgent.retention_gap == 'unknown' and urgent.oldest_retained_id == 10)
assert(json.decode(module.next_urgent_announcements('10', '9')).retention_gap == 'possible')
assert(json.decode(module.next_urgent_announcements('10', '10')).retention_gap == 'not_detected')
assert(json.decode(module.next_urgent_announcements('10', '99')).retention_gap == 'not_detected')
local recent = module.poll_urgent_announcements('')
assert(#recent.ids == 1 and recent.ids[1] == 10)
assert(recent.last_scanned_id == 15 and not recent.has_more)
assert(recent.newest_mundane_id == 15)
local forward = module.poll_urgent_announcements('10')
assert(#forward.ids == 0)
assert(forward.last_scanned_id == 15 and not forward.has_more and not forward.retention_gap)
assert(module.poll_urgent_announcements('9').retention_gap)
assert(not pcall(module.poll_urgent_announcements, '-1'))

for i = 16, 320 do
    table.insert(entries, {id = i, type = 2, flags = {announcement = true},
        year = 250, time = i, text = 'Cancelled'})
end
local bounded = module.poll_urgent_announcements('15')
assert(#bounded.ids == 0 and bounded.last_scanned_id == 271 and bounded.has_more)
assert(bounded.newest_mundane_id == 320)
local remainder = module.poll_urgent_announcements(tostring(bounded.last_scanned_id))
assert(remainder.last_scanned_id == 320 and not remainder.has_more)
assert(remainder.newest_mundane_id == 320)
for i = #entries, 7, -1 do entries[i] = nil end
for index = #entries, 1, -1 do entries[index] = nil end
assert(#module.poll_urgent_announcements('').ids == 0)
assert(json.decode(module.next_urgent_announcements('10', '10')).retention_gap == 'unknown')
print('Announcement urgency tests passed.')
