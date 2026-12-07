-- Isolated source/installed-module fixtures. All game objects and observations
-- below are synthetic; loading this file does not replace cached live modules.
local root, installed_root = ...
assert(root)
local json = require('json')
local modules = {}
local stock_scans, descriptions, subfilter_reads, link_reads = 0, 0, 0, 0
local world = {
    map = {region_z = 95}, units = {active = {}},
    buildings = {all = {}, other = {STOCKPILE = {}, BED = {}}},
    manager_orders = {all = {}}, items = {other = {IN_PLAY = {}}},
    raws = {inorganics = {all = {}}, reactions = {reactions = {}}},
}
local fake_df = setmetatable({global = {world = world}}, {__index = df})
local fake_dfhack = {
    units = {},
    df2utf = function(s) return s end,
    translation = {translateName = function() return 'Synthetic location' end},
    isMapLoaded = function() return true end,
    world = {
        isFortressMode = function() return true end,
        getCurrentSite = function() return {buildings = {}} end,
    },
    job = {getManagerOrderName = function(order) return order.name end},
    buildings = {
        getName = function(building) return building.name end,
        getStockpileContents = function(pile) return pile.contents end,
    },
    items = {getDescription = function(item)
        descriptions = descriptions + 1
        return item.description
    end},
}
local function load_module(name)
    if name == 'json' then return json end
    if name == 'dfcompanion.internal.creatures' then return {} end
    if name == 'dfcompanion.internal.items' then
        return {is_stock = function()
            stock_scans = stock_scans + 1
            return true
        end}
    end
    if modules[name] then return modules[name] end
    local short = assert(name:match('^dfcompanion%.internal%.(%w+)$'))
    assert(short == 'common' or short == 'work' or short == 'places')
    local directory = installed_root and installed_root .. '\\hack\\lua\\dfcompanion\\internal\\'
        or root .. '\\lua\\dfcompanion\\internal\\'
    local env = setmetatable({
        df = fake_df, dfhack = fake_dfhack, require = load_module,
    }, {__index = _G})
    modules[name] = assert(loadfile(directory .. short .. '.lua', 't', env))()
    return modules[name]
end

local function requirement()
    return {
        quantity = 2, compare_val = 50, compare_type = df.logic_condition_type.LessThan,
        item_type = df.item_type.FOOD, item_subtype = -1,
        mat_type = -1, mat_index = -1, metal_ore = -1, min_dimension = -1,
        reaction_class = '', has_material_reaction_product = '',
        has_tool_use = df.tool_uses.NONE, reaction_id = 0, reagent_index = 0,
        flags1 = {}, flags2 = {}, flags3 = {}, flags4 = 0, flags5 = 0,
        contains = {}, dye_color = -1,
    }
end
local reagents = {}
for i = 0, 11 do reagents[i] = {code = 'SYNTHETIC_REAGENT_' .. i, flags = {}} end
world.raws.reactions.reactions[0] = {code = 'SYNTHETIC_REACTION', reagents = reagents}
world.items.other.IN_PLAY[1] = {
    getType = function() return df.item_type.FOOD end,
    getMaterial = function() return -1 end,
    getMaterialIndex = function() return -1 end,
    getStackSize = function() return 5 end,
    flags = {rotten = false},
}
for id = 30, 1, -1 do
    local order = {
        id = id, name = 'Synthetic meal order ' .. id,
        amount_left = 5, amount_total = 10, status = {active = true, validated = false},
        frequency = df.workquota_frequency_type.Daily,
        item_type = df.item_type.FOOD, item_subtype = -1,
        job_type = df.job_type.PrepareMeal, mat_type = -1, mat_index = -1,
        reaction_name = '', specflag = {encrust_flags = {}}, material_category = {},
        workshop_id = -1, max_workshops = 0,
        item_conditions = {}, order_conditions = {}, items = {elements = {}},
    }
    for i = 1, 12 do
        local condition, input = requirement(), requirement()
        for reagent = 0, 11 do
            table.insert(condition.contains, reagent)
            table.insert(input.contains, reagent)
        end
        if id == 30 and i == 12 then
            condition.reaction_class = 'CONDITION_BEYOND_CAP'
            input.has_material_reaction_product = 'REQUIREMENT_BEYOND_CAP'
        end
        table.insert(order.item_conditions, condition)
        table.insert(order.items.elements, input)
        table.insert(order.order_conditions, {
            order_id = i, condition = df.workquota_order_condition_type.Completed,
            flags = {satisfied = false},
        })
    end
    table.insert(world.manager_orders.all, order)
end
local function link(id)
    return {id = id, name = 'Synthetic routing target ' .. id,
        getType = function() return df.building_type.Stockpile end}
end
for id = 1, 30 do
    local filters = {}
    for i = 1, 12 do filters['selector_' .. i] = {0, 1, 0, 1, 1, 0} end
    local settings = {flags = {food = true}}
    setmetatable(settings, {__pairs = function()
        subfilter_reads = subfilter_reads + 1
        return next, {flags = settings.flags, food = filters}, nil
    end})
    local links = {give_to_pile = {}, take_from_pile = {}, give_to_workshop = {}, take_from_workshop = {}}
    for _, direction in pairs(links) do
        for i = 1, 8 do table.insert(direction, link(i)) end
    end
    local pile = {
        id = id, name = 'Synthetic food pile ' .. id,
        x1 = id, y1 = 0, x2 = id + 4, y2 = 4, z = 47,
        room = {}, settings = settings, stockpile_flag = {use_links_only = true},
        getStockpileLinks = function()
            link_reads = link_reads + 1
            return links
        end,
        contents = {},
    }
    if id ~= 30 then
        for i = 1, 7 do
            table.insert(pile.contents, {
                description = 'Synthetic food group ' .. i,
                pos = {x = id, y = i % 5, z = 47},
                getStackSize = function() return i end,
            })
        end
    end
    table.insert(world.buildings.other.STOCKPILE, pile)
    table.insert(world.buildings.all, {
        id = 1000 + id, type = df.civzone_type.Dormitory, name = 'Synthetic dormitory ' .. id,
        location_id = -1, assigned_unit_id = -1, assigned_units = {1, 2},
        x1 = id, x2 = id + 4, y1 = 0, y2 = 4, z = id % 2 == 0 and 47 or 46,
        room = {}, getType = function() return df.building_type.Civzone end,
    })
end
table.insert(world.buildings.all, {
    id = 2000, type = df.civzone_type.Bedroom, name = 'Synthetic bedroom',
    location_id = -1, assigned_unit_id = -1, assigned_units = {},
    x1 = 0, x2 = 4, y1 = 0, y2 = 4, z = 47, room = {},
    getType = function() return df.building_type.Civzone end,
})
local work = load_module('dfcompanion.internal.work')
local places = load_module('dfcompanion.internal.places')
local function decode(text) return json.decode(text) end
local function equivalent_pages(key, query)
    local first
    for _, detail in ipairs({'index', 'summary', 'full'}) do
        local page = decode(query(detail))
        assert(page.total_matching == 30 and page.offset == 10 and page.next_offset == 20)
        assert(#page[key] == 10)
        for i, row in ipairs(page[key]) do
            if first then assert(row.id == first[key][i].id) end
        end
        first = first or page
    end
end

local summary = decode(work.list_work_orders('', 0))
assert(summary.detail == 'summary' and #summary.work_orders == 10 and summary.next_offset == 10)
assert(stock_scans == 0)
assert(summary.work_orders[1].item_conditions == nil and summary.work_orders[1].requirement_count == 12)
local index = decode(work.list_work_orders('', 0, 10, 'index'))
assert(index.work_orders[1].amount_left == nil and stock_scans == 0)
equivalent_pages('work_orders', function(detail) return work.list_work_orders('', 10, 10, detail) end)
for _, detail in ipairs({'index', 'summary', 'full'}) do
    for _, search in ipairs({'CONDITION_BEYOND_CAP', 'REQUIREMENT_BEYOND_CAP'}) do
        local page = decode(work.list_work_orders(search, 0, 10, detail))
        assert(page.total_matching == 1 and page.work_orders[1].id == 30)
    end
    assert(decode(work.list_work_orders('no match', 0, 10, detail, 1)).total_matching == 0)
    assert(decode(work.list_work_orders('', 0, 10, detail, 999)).total_matching == 0)
    assert(decode(work.list_work_orders('', 1, 10, detail, 1)).total_matching == 1)
    local full = decode(work.list_work_orders('', 0, 10, 'full', 30)).work_orders[1]
    assert(full.item_conditions_truncated and #full.item_conditions == 10)
    assert(full.requirements_truncated and #full.requirements == 10)
end
local before = descriptions
summary = decode(places.list_stockpiles('', '', 0))
assert(summary.detail == 'summary' and #summary.stockpiles == 10 and summary.empty_in_selection == 1)
assert(summary.stockpiles[1].subfilters == nil and summary.stockpiles[1].stockpile_links == nil)
assert(summary.stockpiles[1].link_counts.give_to_workshops == 8 and subfilter_reads == 0)
assert(descriptions - before == 70)
before = descriptions
local links_before = link_reads
index = decode(places.list_stockpiles('', '', 0, 10, 'index'))
assert(index.stockpiles[1].stacks == nil and index.stockpiles[1].link_counts == nil)
assert(descriptions == before and subfilter_reads == 0 and link_reads == links_before)
equivalent_pages('stockpiles', function(detail) return places.list_stockpiles('', '', 10, 10, detail) end)
for _, detail in ipairs({'index', 'summary', 'full'}) do
    assert(decode(places.list_stockpiles('wood', '', 0, 10, detail, 1)).total_matching == 0)
    assert(decode(places.list_stockpiles('', '', 0, 10, detail, 999)).total_matching == 0)
    local page = decode(places.list_stockpiles('food', 'pile 30', 0, 10, detail, 30))
    assert(page.total_matching == 1 and page.empty_in_selection == 1 and page.stockpiles[1].id == 30)
end
local full = decode(places.list_stockpiles('', '', 0, 1, 'full')).stockpiles[1]
assert(#full.stockpile_links.give_to_workshops == 8 and full.subfilters.food.selector_1.enabled == 3)
assert(full.stacks == 7 and full.total_quantity == 28 and #full.largest_contents == 5 and full.more_item_kinds == 2)
local no_links = world.buildings.other.STOCKPILE[1].getStockpileLinks
world.buildings.other.STOCKPILE[1].getStockpileLinks = function() return nil end
assert(decode(places.list_stockpiles('', '', 0, 1)).stockpiles[1].link_counts == nil)
world.buildings.other.STOCKPILE[1].getStockpileLinks = no_links

summary = decode(places.list_zones('', 0))
assert(summary.detail == 'summary' and #summary.zones == 10 and summary.total_matching == 30)
assert(summary.zone_types_scope == 'fortress')
local floor = decode(places.list_zones('DORMITORY', 0, 50, 'index', '', 42))
assert(floor.total_matching == 15 and #floor.zones == 15)
assert(json.encode(floor.zone_types) == json.encode(summary.zone_types))
assert(floor.zones[1].area == nil and floor.zones[1].assigned_creature_count == nil)
for _, detail in ipairs({'index', 'summary', 'full'}) do
    assert(decode(places.list_zones('', 0, 10, detail, 2000)).total_matching == 0)
    assert(decode(places.list_zones('', 0, 10, detail, 999)).total_matching == 0)
    assert(decode(places.list_zones('tomb', 0, 10, detail, 1002)).total_matching == 0)
    assert(decode(places.list_zones('', 0, 10, detail, 1002, 41)).total_matching == 0)
    local page = decode(places.list_zones('dormitory', 0, 10, detail, 1002, 42))
    assert(page.total_matching == 1 and page.zones[1].position.z == 42)
end
equivalent_pages('zones', function(detail) return places.list_zones('', 10, 10, detail) end)
assert(not pcall(work.list_work_orders, '', 0, 10, 'bad'))
assert(not pcall(places.list_stockpiles, '', '', 0, 10, 'summary', -1))
assert(not pcall(places.list_zones, '', 0, 10, 'summary', '', 'bad'))

local results = {work_orders = {}, stockpiles = {}}
for _, detail in ipairs({'index', 'summary', 'full'}) do
    results.work_orders[detail] = work.list_work_orders('', 0, 10, detail)
    results.stockpiles[detail] = places.list_stockpiles('', '', 0, 10, detail)
end
results.work_orders.full_25 = work.list_work_orders('', 0, 25, 'full')
results.stockpiles.full_25 = places.list_stockpiles('', '', 0, 25, 'full')
return results
