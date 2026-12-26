local places = reqscript('internal/dfcompanion/places')

local orders, workshops = {}, {}
for i = 1, 60 do
    table.insert(orders, {id = i, name = 'ordinary'})
    table.insert(workshops, {id = i, name = 'workshop', jobs = {}})
end
workshops[60].jobs = {
    {id = 1}, {id = 2}, {id = 3},
    {id = 4, order_id = 60, search_requirements = {}},
}
for i = 1, 10 do table.insert(workshops[60].jobs[4].search_requirements, {material = 'OTHER'}) end
table.insert(workshops[60].jobs[4].search_requirements, {material = 'INORGANIC:STEEL'})
local selected_workshops, selected_orders =
    places.select_production_rows(workshops, orders, 'steel', nil, nil)
assert(#selected_workshops == 1 and selected_workshops[1].id == 60)
assert(#selected_workshops[1].jobs == 1 and selected_workshops[1].jobs[1].id == 4)
assert(#selected_orders == 1 and selected_orders[1].id == 60)

orders, workshops = {}, {}
for i = 1, 60 do
    table.insert(orders, {id = i, name = 'ordinary'})
    table.insert(workshops, {id = i, name = 'workshop', jobs = {}})
end
workshops[60].jobs = {{id = 1}, {id = 2}, {id = 3}, {id = 4, order_id = 60}}
selected_workshops, selected_orders = places.select_production_rows(workshops, orders, '', nil, 60)
assert(#selected_workshops == 1 and selected_workshops[1].jobs[1].id == 4)
assert(#selected_orders == 1 and selected_orders[1].id == 60)

orders, workshops = {}, {}
for i = 1, 60 do
    table.insert(orders, {id = i, name = 'ordinary'})
    table.insert(workshops, {id = i, name = 'workshop', jobs = {}})
end
orders[60].name = 'steel'
workshops[60].jobs = {{id = 4, order_id = 60}}
selected_workshops, selected_orders = places.select_production_rows(workshops, orders, 'steel', 60, nil)
assert(#selected_workshops == 1 and selected_workshops[1].jobs[1].id == 4)
assert(#selected_orders == 1 and selected_orders[1].id == 60)

local requirement = {
    item_type = df.item_type.BOULDER, item_subtype = -1,
    mat_type = -1, mat_index = -1, reaction_class = 'FLUX',
}
local pile = assert(df.global.world.buildings.other.STOCKPILE[0], 'A stockpile is required')
local item = {
    item_type = df.item_type.BOULDER, subtype = -1, mat_type = 0, mat_index = 1,
    reaction_classes = {FLUX = true}, quantity = 2, dimension = 2,
    forbidden = true, reserved = false, contained = true,
    x = pile.x1, y = pile.y1, z = pile.z,
}
local key = item.x .. ':' .. item.y .. ':' .. item.z
local result = places.observe_requirement(requirement, {item}, {pile}, {[key] = pile}, {[pile.id] = true})
assert(result.quantity == 2 and result.contained_quantity == 2 and result.forbidden_quantity == 2)
assert(result.eligibility == 'unknown' and result.pathability == 'unknown')
assert(result.stockpiles[1].id == pile.id and result.stockpiles[1].input_link)
result = places.observe_requirement(requirement, {item}, {pile}, {[key] = pile}, {})
assert(result.stockpiles[1].input_link == false)

if #df.global.world.buildings.other.STOCKPILE >= 4 then
    local stock, piles, cache = {}, {}, {}
    for i = 0, 3 do
        local candidate_pile = df.global.world.buildings.other.STOCKPILE[i]
        local candidate = {
            item_type = item.item_type, subtype = item.subtype, mat_type = item.mat_type,
            mat_index = item.mat_index, reaction_classes = item.reaction_classes,
            quantity = 1, dimension = 1, x = candidate_pile.x1,
            y = candidate_pile.y1, z = candidate_pile.z,
        }
        table.insert(stock, candidate)
        table.insert(piles, candidate_pile)
        cache[candidate.x .. ':' .. candidate.y .. ':' .. candidate.z] = candidate_pile
    end
    result = places.observe_requirement(requirement, stock, piles, cache, {})
    assert(result.quantity == 4 and result.stockpile_count == 4)
    assert(#result.stockpiles == 3 and result.stockpiles_truncated)
end

item.reaction_classes = nil
result = places.observe_requirement(requirement, {item}, {pile}, {[key] = pile}, nil)
assert(result.quantity == 0 and result.unknown_material_stacks == 1)
requirement.item_type = df.item_type.NONE
result = places.observe_requirement(requirement, {item}, {pile}, {[key] = pile}, nil)
assert(result.status == 'unsupported' and result.quantity == nil)
requirement.item_type, requirement.mat_index = df.item_type.BOULDER, 1
result = places.observe_requirement(requirement, {item}, {pile}, {[key] = pile}, nil)
assert(result.status == 'unsupported' and result.quantity == nil)

print('production diagnostic tests passed')
