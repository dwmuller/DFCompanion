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
local common = {
    json = json, U = U, STRESS_NAMES = {[0] = 'fine'},
    text = function(value) return value or '' end,
    name_of = function(u) return 'Unit ' .. u.id end,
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
print('Unit relations tests passed.')
