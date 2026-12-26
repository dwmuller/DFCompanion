local root = assert(...)
local json = require('json')

local function unit(id, kind, skills, mining)
    return {
        id = id, kind = kind, job = {}, military = {squad_id = -1},
        flags4 = {only_do_assigned_jobs = false},
        status = {current_soul = skills and {skills = skills} or nil, labors = {[0] = mining}},
        body = {components = {body_part_status = {}}, wounds = {}, blood_max = 100, blood_count = 100},
        counters = {pain = 0},
        status2 = {limbs_stand_count = 2, limbs_stand_max = 2, limbs_grasp_count = 2, limbs_grasp_max = 2},
    }
end
local units = {
    unit(1, 'citizen', {{id = 0, rating = 5, experience = 10}, {id = 1, rating = 4, experience = 0}}, true),
    unit(2, 'resident', {{id = 1, rating = 3, experience = 0}}, true),
    unit(3, 'citizen', nil, true),
    unit(4, 'citizen', {{id = 1, rating = 0, experience = 0}}, false),
    unit(5, 'dead', {{id = 1, rating = 9, experience = 0}}, true),
    unit(6, 'visitor', {{id = 1, rating = 9, experience = 0}}, true),
}
local U = {
    isDead = function(u) return u.kind == 'dead' end,
    isCitizen = function(u) return u.kind == 'citizen' end,
    isResident = function(u) return u.kind == 'resident' end,
    getVisibleName = function(u) return 'Unit ' .. u.id end,
    getRaceReadableName = function() return 'dwarf' end,
    getProfessionName = function() return 'worker' end,
    getAge = function() return 30 end,
    getPosition = function() end,
    isFemale = function() return false end,
    isMale = function() return false end,
    getMainSocialActivity = function() end,
    getStressCategory = function() return 3 end,
    getNoblePositions = function() return {} end,
}
local df = {
    global = {world = {units = {active = units}}},
    job_skill = {[0] = 'ARMOR', [1] = 'ARMORSMITH', ARMOR = 0, ARMORSMITH = 1,
        attrs = {[0] = {caption = 'Armor', type = 0}, [1] = {caption = 'Armorsmith', type = 0}}},
    job_skill_class = {[0] = 'Normal'},
    unit_labor = {_first_item = 0, _last_item = 0, [0] = 'MINE', attrs = {[0] = {caption = 'Mining'}}},
    work_detail_mode = {Default = 0, EverybodyDoesThis = 1, NobodyDoesThis = 2, OnlySelectedDoesThis = 3},
    physical_attribute_type = {}, mental_attribute_type = {}, job_type = {Sleep = 1},
}
local dfhack = {units = U, df2utf = function(value) return value end,
    translation = {translateName = function(name) return name end}}
local directory = root .. '\\lua\\scripts_modinstalled\\internal\\dfcompanion\\'
local common_environment = setmetatable({df = df, dfhack = dfhack}, {__index = _G})
assert(loadfile(directory .. 'common.lua', 't', common_environment))()
local common = common_environment
local environment = setmetatable({df = df, dfhack = dfhack}, {__index = _G})
environment.reqscript = function(name)
    if name == 'internal/dfcompanion/common' then return common end
    assert(name == 'internal/dfcompanion/automation')
    return {}
end
local creatures = environment
assert(loadfile(directory .. 'creatures.lua', 't', environment))()
local function search(options)
    return json.decode(creatures.find_candidates(json.encode(options)))
end

assert(search({skill = 'armor'}).total_matching == 2)
local result = search({skill = 'armor', skill_key = 'ARMORSMITH', min_skill_level = 0,
    coverage_labor = 'Mining', coverage_skill_key = 'armorsmith', coverage_min_skill_level = 0})
assert(result.total_matching == 3 and #result.candidates == 3)
local rows = {}
for _, row in ipairs(result.candidates) do rows[row.id] = row end
assert(rows[1].matching_skills[1].key == 'armorsmith' and rows[1].race == 'dwarf')
assert(rows[1].citizen and not rows[1].resident and rows[2].resident and not rows[2].citizen)
assert(rows[1].coverage.labor_enabled and rows[1].coverage.other_enabled == 2)
assert(rows[1].coverage.other_with_recorded_skill == 1 and rows[1].coverage.other_without_soul == 1)
assert(rows[1].coverage.skill_status == 'recorded' and rows[1].coverage.skill.level == 4)
assert(not rows[4].coverage.labor_enabled and rows[4].coverage.other_enabled == 3)
assert(rows[4].coverage.other_with_recorded_skill == 2 and rows[4].coverage.other_without_soul == 1)
assert(result.coverage.min_skill_level == 0 and result.coverage.labor == 'mining')

result = search({skill_key = 'armor'})
assert(result.total_matching == 1 and result.candidates[1].id == 1)
result = search({coverage_labor = 'mining', coverage_skill_key = 'armorsmith', limit = 1})
assert(result.total_matching == 4 and result.candidates[1].coverage.other_with_recorded_skill == 1)
result = search({coverage_labor = 'mining', coverage_skill_key = 'armor'})
assert(result.candidates[2].coverage.skill_status == 'unrecorded')
assert(result.candidates[3].coverage.skill_status == 'unavailable')
assert(search({skill_key = 'not_a_skill'}).error)
assert(search({coverage_labor = 'not_a_labor'}).error)
assert(search({coverage_skill_key = 'armor'}).error)
assert(search({coverage_labor = 'mining', coverage_min_skill_level = 1}).error)
assert(search({coverage_labor = 'mining', coverage_skill_key = 'armor', coverage_min_skill_level = -1}).error)
print('candidate coverage fixture passed')
