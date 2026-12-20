local root, installed_root = ...
assert(root)
local path = installed_root
    and installed_root .. '\\hack\\lua\\dfcompanion\\internal\\creatures.lua'
    or root .. '\\lua\\dfcompanion\\internal\\creatures.lua'
local json = require('json')

local function unit(id, histfig_id, kind)
    return {
        id = id, hist_figure_id = histfig_id, kind = kind,
        job = {}, military = {squad_id = -1}, inventory = {},
        relationship_ids = {}, counters = {death_id = -1},
    }
end
local units = {
    unit(1, 100, 'citizen'),
    unit(2, 101, 'resident'),
    unit(3, -1, 'citizen'),
    unit(4, 404, 'resident'),
    unit(5, 100, 'pet'),
    unit(6, 100, 'dead'),
}
local figures = {
    [100] = {entity_links = {}, histfig_links = {}},
    [101] = {
        entity_links = {{kind = 'member', entity_id = 1, link_strength = 42},
            {kind = 'member', entity_id = 3, link_strength = 20},
            {kind = 'other', entity_id = 2, link_strength = 99}},
        histfig_links = {{kind = 'deity', target_hf = 200, link_strength = 33},
            {kind = 'other', target_hf = 201, link_strength = 90}},
    },
    [200] = {name = 'A deity'},
}
local entities = {
    [1] = {type = 1, name = 'A guild'},
    [2] = {type = 2, name = 'A religion'},
    [3] = {type = 3, name = 'A civilization'},
}
local U = {
    isDead = function(u) return u.kind == 'dead' end,
    isCitizen = function(u) return u.kind == 'citizen' or u.kind == 'dead' end,
    isResident = function(u) return u.kind == 'resident' end,
    isFortControlled = function(u) return u.kind == 'pet' end,
    getRaceReadableName = function() return 'dwarf' end,
    getProfessionName = function() return 'worker' end,
    getAge = function() return 30 end,
    getReadableName = function(u) return 'Unit ' .. u.id end,
    getMainSocialActivity = function() end,
    getStressCategory = function() return 0 end,
    getNoblePositions = function() return {} end,
    isDomesticated = function() return true end,
    isWar = function() return false end,
    isHunter = function() return false end,
    isGrazer = function() return false end,
    isAvailableForAdoption = function() return false end,
    isMarkedForSlaughter = function() return false end,
    isMarkedForGelding = function() return false end,
    isMarkedForTraining = function() return false end,
    isMarkedForTaming = function() return false end,
    getVisibleName = function(figure) return figure.name end,
}
local long_names = false
local oversized_name = false
local common = {
    json = json, U = U, STRESS_NAMES = {[0] = 'fine'},
    text = function(value) return value or '' end,
    name_of = function(u)
        if oversized_name then return string.rep('x', 13000) end
        if long_names then return 'Long name ' .. u.id .. ' ' .. string.rep('x', 300) end
        return 'Unit ' .. u.id
    end,
    position_of = function() end,
    sex_of = function() end,
    unit_name_by_id = function() end,
}
local env = setmetatable({
    df = {
        global = {world = {units = {active = units, all = units}}},
        historical_figure = {find = function(id) return figures[id] end},
        historical_entity = {find = function(id) return entities[id] end},
        historical_entity_type = {Guild = 1, Religion = 2, [1] = 'Guild', [2] = 'Religion'},
        histfig_entity_link_memberst = {is_instance = function(_, link) return link.kind == 'member' end},
        histfig_hf_link_deityst = {is_instance = function(_, link) return link.kind == 'deity' end},
        work_detail_mode = {Default = 0, EverybodyDoesThis = 1, NobodyDoesThis = 2,
            OnlySelectedDoesThis = 3},
        unit_relationship_type = {PetOwner = 1, RiderMount = 2},
        incident = {find = function() end},
        job_type = {Sleep = 1},
    },
    dfhack = {
        units = U,
        df2utf = function(value) return value end,
        translation = {translateName = function(name) return name end},
    },
    require = function(name)
        if name == 'dfcompanion.internal.common' then return common end
        assert(name == 'dfcompanion.internal.automation')
        return {}
    end,
}, {__index = _G})
local common_path = installed_root
    and installed_root .. '\\hack\\lua\\dfcompanion\\internal\\common.lua'
    or root .. '\\lua\\dfcompanion\\internal\\common.lua'
local helpers = assert(loadfile(common_path, 't', setmetatable({
    dfhack = {units = U},
    require = function(name) assert(name == 'json'); return json end,
}, {__index = _G})))()
common.optional_integer = helpers.optional_integer
common.paged = helpers.paged
local creatures = assert(loadfile(path, 't', env))()
local result = json.decode(creatures.known_creatures(json.encode({
    ids = {1, 2, 3, 4, 5, 6}, parts = {relations = true},
})))
local by_id = {}
for _, group in ipairs({'residents', 'pets', 'dead'}) do
    for _, row in ipairs(result[group]) do by_id[row.id] = row.relations end
end

assert(by_id[1] and not by_id[1].error)
assert(type(by_id[1].affiliations) == 'table' and next(by_id[1].affiliations) == nil)
assert(type(by_id[1].worshipped_deities) == 'table' and next(by_id[1].worshipped_deities) == nil)
assert(#by_id[2].affiliations == 1 and by_id[2].affiliations[1].name == 'A guild')
assert(by_id[2].affiliations[1].entity_type == 'guild' and by_id[2].affiliations[1].link_strength == 42)
assert(#by_id[2].worshipped_deities == 1 and by_id[2].worshipped_deities[1].name == 'A deity')
assert(by_id[2].worshipped_deities[1].link_strength == 33)
for _, id in ipairs({3, 4}) do
    assert(by_id[id].error == 'This unit has no historical figure data.')
    assert(by_id[id].affiliations == nil and by_id[id].worshipped_deities == nil)
end
for _, id in ipairs({5, 6}) do
    assert(by_id[id].error == 'Only living citizens and residents have relation data.')
    assert(by_id[id].affiliations == nil and by_id[id].worshipped_deities == nil)
end

figures[101].histfig_links = {
    {kind = 'deity', target_hf = 202, link_strength = 12},
    {kind = 'deity', target_hf = 203, link_strength = 12},
    {kind = 'deity', target_hf = 201, link_strength = 33},
    {kind = 'deity', target_hf = 200, link_strength = 33},
    {kind = 'other', target_hf = 204, link_strength = 99},
}
figures[102] = {entity_links = {}, histfig_links = {
    {kind = 'deity', target_hf = 299, link_strength = 0},
}}
table.insert(units, unit(7, 102, 'citizen'))
figures[100].histfig_links = {
    {kind = 'deity', target_hf = 200, link_strength = 70},
    {kind = 'deity', target_hf = 203, link_strength = 20},
}
local function list(options)
    return json.decode(creatures.list_deities(json.encode(options or {})))
end
local index = list()
assert(index.total_residents == 5 and index.residents_without_historical_figure == 2)
assert(index.warning and index.total_matching == 5 and index.returned == 5)
local deities = {}
for _, deity in ipairs(index.deities) do
    deities[deity.historical_figure_id] = deity
    assert(deity.worshippers == nil)
end
assert(deities[200].name == 'A deity' and deities[200].worshipper_count == 2)
assert(deities[203].worshipper_count == 2 and deities[202].worshipper_count == 1)
assert(deities[299].deity_data_unavailable and deities[299].matching_worshipper_count == 1)
assert(deities[204] == nil) -- non-deity links are not worship

local page = list({limit = 2})
assert(page.returned == 2 and page.next_offset == 2 and page.total_matching == 5)
assert(page.deities[1].historical_figure_id == 201 and page.deities[2].historical_figure_id == 202)
local next_page = list({offset = page.next_offset, limit = 2})
assert(next_page.deities[1].historical_figure_id == 203 and next_page.next_offset == 4)
local last_page = list({offset = 4, limit = 2})
assert(last_page.deities[1].historical_figure_id == 200 and last_page.next_offset == nil)

local selected = list({deity_id = 200, worshippers_limit = 1}).deities[1]
assert(selected.worshipper_count == 2 and selected.matching_worshipper_count == 2)
assert(selected.returned_worshippers == 1 and selected.next_worshippers_offset == 1)
assert(selected.worshippers[1].unit_id == 1 and selected.worshippers[1].name == 'Unit 1')
assert(selected.worshippers[1].link_strength == 70)
selected = list({deity_id = 200, worshippers_offset = 1, worshippers_limit = 1}).deities[1]
assert(selected.worshippers[1].unit_id == 2 and selected.worshippers[1].link_strength == 33)
assert(selected.next_worshippers_offset == nil)
selected = list({deity_id = 200, worshippers_offset = 2}).deities[1]
assert(selected.returned_worshippers == 0 and next(selected.worshippers) == nil)
assert(selected.next_worshippers_offset == nil)

local filtered = list({unit_id = 2})
assert(filtered.total_matching == 4) -- one resident worships all four, including weaker links
filtered = list({deity_name = 'A DEITY', min_worshippers = 2})
assert(filtered.total_matching == 1 and filtered.deities[1].historical_figure_id == 200)
filtered = list({min_link_strength = 50})
assert(filtered.total_matching == 1 and filtered.deities[1].matching_worshipper_count == 1)
assert(filtered.deities[1].worshipper_count == 2)
assert(list({min_link_strength = 50, min_worshippers = 2}).total_matching == 0)
assert(list({unit_id = 5}).total_matching == 0) -- pets are not residents
assert(list({unit_id = 6}).total_matching == 0) -- deceased units are not residents
assert(list({deity_id = 999}).total_matching == 0)
selected = list({deity_id = 299, worshipper_name = 'UNIT 7'}).deities[1]
assert(selected.worshippers[1].unit_id == 7 and selected.worshippers[1].link_strength == 0)
assert(selected.deity_data_unavailable and selected.name == nil)

for _, options in ipairs({
    {deity_id = -1}, {min_link_strength = -1}, {limit = 0}, {limit = 51},
    {offset = 5001}, {worshippers_offset = 0}, {worshippers_limit = 1},
    {deity_id = 200, worshippers_limit = 51},
}) do
    assert(not pcall(creatures.list_deities, json.encode(options)))
end

figures[200].name = string.rep('x', 7000)
figures[201] = {name = string.rep('x', 7000)}
local bounded_index = creatures.list_deities(json.encode({limit = 50}))
assert(#bounded_index <= 12 * 1024)
bounded_index = json.decode(bounded_index)
assert(bounded_index.returned == 4 and bounded_index.next_offset == 4)
assert(list({offset = bounded_index.next_offset}).deities[1].historical_figure_id == 201)
figures[200].name = 'A deity'
figures[201] = nil

for id = 10, 59 do table.insert(units, unit(id, 100, 'citizen')) end
long_names = true
local encoded = creatures.list_deities(json.encode({deity_id = 200, worshippers_limit = 50}))
assert(#encoded <= 12 * 1024)
local bounded = json.decode(encoded).deities[1]
assert(bounded.returned_worshippers > 0 and bounded.returned_worshippers < 50)
assert(bounded.next_worshippers_offset == bounded.returned_worshippers)
assert(bounded.matching_worshipper_count == 52)
local continuation = list({deity_id = 200, worshippers_offset = bounded.next_worshippers_offset,
    worshippers_limit = 50}).deities[1]
assert(continuation.worshippers[1].unit_id ~= bounded.worshippers[#bounded.worshippers].unit_id)
oversized_name = true
assert(not pcall(creatures.list_deities, json.encode({deity_id = 200})))
print('Unit relations tests passed.')
