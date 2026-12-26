local common = require('dfcompanion.internal.common')
local work = require('dfcompanion.internal.work')
local items = require('dfcompanion.internal.items')
local U = common.U
local text = common.text
local name_of = common.name_of
local ui_z = common.ui_z
local position_of = common.position_of
local words = common.words
local unit_name_by_id = common.unit_name_by_id
local is_finished = common.is_finished
local set_flags = common.set_flags
local zone_area = common.zone_area
local zone_contains = common.zone_contains
local paged = common.paged
local reply = common.reply

local MAX_WORKSHOP_JOBS_LISTED = 3
local MAX_WORKSHOP_JOB_REQUIREMENTS = 10

local function zone_row(zone, location_names)
    local row = {
        id = zone.id,
        type = words(df.civzone_type[zone.type] or 'unknown'),
        name = zone.name ~= '' and text(zone.name) or nil,
        location = zone.location_id >= 0 and location_names[zone.location_id] or nil,
        area = zone_area(zone),
        position = {x = (zone.x1 + zone.x2) // 2, y = (zone.y1 + zone.y2) // 2, z = ui_z(zone.z)},
    }
    if zone.assigned_unit_id >= 0 then
        row.assigned_unit = {id = zone.assigned_unit_id, name = unit_name_by_id(zone.assigned_unit_id)}
    end
    if #zone.assigned_units > 0 then
        row.assigned_creature_count = #zone.assigned_units
    end
    return row
end

local function link_row(building)
    return {
        id = building.id,
        name = text(dfhack.buildings.getName(building)),
        type = words(df.building_type[building:getType()] or 'unknown'),
    }
end

local function linked_buildings(link_list)
    local rows = {}
    for _, building in ipairs(link_list) do
        table.insert(rows, link_row(building))
    end
    table.sort(rows, function(a, b) return a.id < b.id end)
    return rows
end

local function stockpile_links(building)
    local links = building:getStockpileLinks()
    if not links then
        return nil
    end
    return {
        give_to_stockpiles = linked_buildings(links.give_to_pile),
        take_from_stockpiles = linked_buildings(links.take_from_pile),
        give_to_workshops = linked_buildings(links.give_to_workshop),
        take_from_workshops = linked_buildings(links.take_from_workshop),
    }
end

local function stockpile_link_counts(building)
    local links = building:getStockpileLinks()
    if not links then return nil end
    return {
        give_to_stockpiles = #links.give_to_pile,
        take_from_stockpiles = #links.take_from_pile,
        give_to_workshops = #links.give_to_workshop,
        take_from_workshops = #links.take_from_workshop,
    }
end

local MATERIAL_FILTER_RULES = {
    ammo = {mats = 'metal'},
    armor = {mats = 'metal'},
    bars_blocks = {bars_mats = 'metal', blocks_mats = 'metal_stone'},
    coins = {mats = 'any'},
    finished_goods = {mats = 'craft'},
    furniture = {mats = 'metal_stone'},
    gems = {rough_mats = 'gem', cut_mats = 'gem_stone'},
    stone = {mats = 'stone'},
    weapons = {mats = 'metal_stone'},
    wood = {mats = 'wood'},
}
local MAX_SELECTED_STONE_MATERIALS = 10

local function selector_enabled(value)
    return value == true or (type(value) == 'number' and value ~= 0)
end

-- Material vectors include unused slots set to 1. Match DFHack stockpiles'
-- category eligibility rules before interpreting these as enabled choices.
local function material_filter_allows(rule, index)
    if rule == 'wood' then
        local plant = assert(df.global.world.raws.plants.all[index], 'Unknown stockpile plant')
        return plant.flags.TREE
    end
    local material = assert(dfhack.matinfo.decode(0, index), 'Unknown stockpile inorganic')
    local flags = material.material.flags
    if rule == 'stone' then
        local raw_flags = material.inorganic.flags
        return (flags.IS_STONE and not flags.NO_STONE_STOCKPILE)
            or (raw_flags.SOIL and not raw_flags.AQUIFER), material
    elseif rule == 'metal' then
        return flags.IS_METAL, material
    elseif rule == 'metal_stone' then
        return flags.IS_METAL or flags.IS_STONE, material
    elseif rule == 'gem' then
        return flags.IS_GEM, material
    elseif rule == 'gem_stone' then
        return flags.IS_GEM or flags.IS_STONE, material
    elseif rule == 'craft' then
        return flags.IS_GEM or flags.IS_METAL or flags.IS_STONE, material
    elseif rule == 'any' then
        return true, material
    end
    error('Unknown stockpile material rule: ' .. tostring(rule))
end

local function subfilter_summary(settings, accepts)
    local result = {}
    for category, group in pairs(settings) do
        if category ~= 'flags' and accepts[category] then
            local filters = {}
            for name, value in pairs(group) do
                if type(value) == 'boolean' then
                    filters[name] = value
                else
                    local enabled, total = 0, 0
                    local rule = MATERIAL_FILTER_RULES[category]
                        and MATERIAL_FILTER_RULES[category][name]
                    local names = rule == 'stone' and {} or nil
                    for index, selected in ipairs(value) do
                        local allowed, material = true, nil
                        if rule then
                            allowed, material = material_filter_allows(rule, index)
                        end
                        if allowed then
                            total = total + 1
                            if selector_enabled(selected) then
                                enabled = enabled + 1
                                if names and #names < MAX_SELECTED_STONE_MATERIALS then
                                    local stone_material = assert(material, 'Missing stockpile stone material')
                                    table.insert(names, text(stone_material:toString()))
                                end
                            end
                        end
                    end
                    if #value > 0 then
                        local summary = {enabled = enabled, total = total}
                        if rule then
                            summary.ignored_entries = #value - total
                        end
                        if names and enabled < total then
                            table.sort(names)
                            summary.selected_materials = names
                            summary.more_selected_materials = enabled - #names
                        end
                        filters[name] = summary
                    end
                end
            end
            if next(filters) then
                result[category] = filters
            end
        end
    end
    return result
end

-- Per-job-item delivery progress: requested quantity from job_items.elements
-- matched against attached job.items refs by job_item_idx (0-based in both).
local function workshop_job_requirements(job)
    local delivered_by_index = {}
    for _, ref in ipairs(job.items) do
        local idx = ref.job_item_idx
        if idx and idx >= 0 and ref.item then
            delivered_by_index[idx] = (delivered_by_index[idx] or 0)
                + ref.item:getTotalDimension()
        end
    end
    local requirements, requested_total, delivered_total = {}, 0, 0
    for i, item in ipairs(job.job_items.elements) do
        -- DFHack's ipairs over a vector yields 0-based indices, matching
        -- job_item_idx, so no adjustment is needed here.
        local idx0 = i
        local requested = item.quantity
        local delivered = math.min(delivered_by_index[idx0] or 0, requested)
        requested_total = requested_total + requested
        delivered_total = delivered_total + delivered
        if #requirements < MAX_WORKSHOP_JOB_REQUIREMENTS then
            local requirement = work.item_requirement_row(
                item, nil, nil, item.reagent_index)
            requirement.index = idx0
            requirement.required_dimension = requested
            requirement.delivered_dimension = delivered
            requirement.remaining_dimension = math.max(0, requested - delivered)
            requirement.quantity_unit = 'dimension'
            requirement.requested = requested
            requirement.delivered = delivered
            requirement.remaining = math.max(0, requested - delivered)
            table.insert(requirements, requirement)
        end
    end
    return requirements, requested_total, delivered_total
end

-- A compact summary of a job's native state. This is a convenience label over
-- stable DF flags, not an inferred root cause; the full flags array is also
-- reported so callers are not limited to this precedence order.
local function workshop_job_state(job, worker)
    if job.flags.suspend then
        return 'suspended'
    end
    if job.flags.item_lost then
        return 'item_lost'
    end
    if not worker then
        return 'unassigned'
    end
    if job.flags.working then
        return 'working'
    end
    if job.flags.fetching then
        return 'fetching'
    end
    if job.flags.bringing then
        return 'bringing'
    end
    return 'assigned'
end

-- Factual reasons a queued job may not be progressing, separate from native
-- state and full flags. These are cues for diagnostics rather than a claim
-- that a hidden DF mechanic is absent.
local function workshop_job_wait_reasons(job, worker, remaining_dimension)
    local reasons = {}
    if job.flags.suspend then
        table.insert(reasons, 'suspended')
    end
    if job.flags.item_lost then
        table.insert(reasons, 'item_lost')
    end
    if remaining_dimension > 0 then
        table.insert(reasons, 'waiting_for_required_items')
    end
    if job.flags.fetching then
        table.insert(reasons, 'fetching_required_items')
    end
    if job.flags.bringing then
        table.insert(reasons, 'bringing_required_items')
    end
    if not worker and not job.flags.suspend and not job.flags.item_lost
            and remaining_dimension == 0 then
        table.insert(reasons, 'waiting_for_worker')
    end
    return reasons
end

-- One queued workshop job: identity, manager-order linkage, worker, native
-- state, and bounded item-requirement delivery progress.
local function workshop_job_row(job)
    local worker = dfhack.job.getWorker(job)
    local requirements, requested_total, delivered_total = workshop_job_requirements(job)
    local remaining_dimension = math.max(0, requested_total - delivered_total)
    local row = {
        id = job.id,
        name = text(dfhack.job.getName(job)),
        job_type = df.job_type[job.job_type] or 'NONE',
        order_id = job.order_id >= 0 and job.order_id or nil,
        reaction = job.reaction_name ~= '' and text(job.reaction_name) or nil,
        state = workshop_job_state(job, worker),
        wait_reasons = workshop_job_wait_reasons(job, worker, remaining_dimension),
        flags = set_flags(job.flags),
        worker = worker and {id = worker.id, name = name_of(worker)} or nil,
        item_requirements_count = #job.job_items.elements,
        requirements_truncated = #job.job_items.elements > MAX_WORKSHOP_JOB_REQUIREMENTS,
        quantity_unit = 'dimension',
        required_dimension = requested_total,
        delivered_dimension = delivered_total,
        remaining_dimension = remaining_dimension,
        items_requested = requested_total,
        items_delivered = delivered_total,
        items_remaining = math.max(0, requested_total - delivered_total),
        requirements = requirements,
    }
    if job.reaction_name ~= '' then
        row.recipe_summary = work.reaction_summary(job.reaction_name)
    end
    return row
end

-- Scans the fortress's buildings, zones and locations once and returns them as
-- Lua tables, uncapped. The exported functions below each return one slice.
local function collect_places()
    local population = {}
    for _, unit in ipairs(df.global.world.units.active) do
        if not U.isDead(unit) and (U.isCitizen(unit) or U.isResident(unit)) then
            population[unit.id] = unit
        end
    end
    local population_count = 0
    for _ in pairs(population) do population_count = population_count + 1 end

    local location_names, locations, location_list = {}, {}, {}
    local site = dfhack.world.getCurrentSite()
    for _, ab in ipairs(site and site.buildings or {}) do
        local location = {
            id = ab.id,
            type = (df.abstract_building_type[ab:getType()] or 'unknown'):lower():gsub('_', ' '),
            name = text(dfhack.translation.translateName(ab.name, true)),
            zone_count = 0,
            area = 0,
        }
        location_names[ab.id] = location.name
        locations[ab.id] = location
        table.insert(location_list, location)
    end

    local groups, group_list, workshops = {}, {}, {}
    local zones, zone_types, bedroom_owners, sleeping_zones = {}, {}, {}, {}
    local bedrooms = {zones = 0, assigned = 0}
    local floors = {}
    local function floor_of(z)
        local floor = floors[z]
        if not floor then
            floor = {z = z, beds = 0, free_beds = 0, bedroom_zones = 0}
            floors[z] = floor
        end
        return floor
    end
    for _, b in ipairs(df.global.world.buildings.all) do
        local btype = b:getType()
        if btype == df.building_type.Civzone then
            local zone_type = words(df.civzone_type[b.type] or 'unknown')
            local area = zone_area(b)
            local summary = zone_types[zone_type]
            if not summary then
                summary = {type = zone_type, count = 0, total_area = 0}
                zone_types[zone_type] = summary
            end
            summary.count = summary.count + 1
            summary.total_area = summary.total_area + area
            local location = locations[b.location_id]
            if location then
                location.zone_count = location.zone_count + 1
                location.area = location.area + area
            end
            if b.type == df.civzone_type.Bedroom then
                table.insert(sleeping_zones, b)
                bedrooms.zones = bedrooms.zones + 1
                local floor = floor_of(ui_z(b.z))
                floor.bedroom_zones = floor.bedroom_zones + 1
                if b.assigned_unit_id >= 0 then
                    bedrooms.assigned = bedrooms.assigned + 1
                    bedroom_owners[b.assigned_unit_id] = true
                end
            else
                if b.type == df.civzone_type.Dormitory then
                    table.insert(sleeping_zones, b)
                end
                table.insert(zones, zone_row(b, location_names))
            end
        else
            local is_workshop = btype == df.building_type.Workshop or btype == df.building_type.Furnace
            if is_workshop then
                local row = {
                    id = b.id,
                    name = text(dfhack.buildings.getName(b)),
                    position = {x = (b.x1 + b.x2) // 2, y = (b.y1 + b.y2) // 2, z = ui_z(b.z)},
                    size = (b.x2 - b.x1 + 1) .. 'x' .. (b.y2 - b.y1 + 1),
                    finished = is_finished(b),
                    job_count = #b.jobs,
                    stockpile_links = stockpile_links(b),
                }
                if #b.jobs > 0 then
                    row.jobs = {}
                    for i = 0, math.min(#b.jobs, MAX_WORKSHOP_JOBS_LISTED) - 1 do
                        local job = b.jobs[i]
                        if job then
                            table.insert(row.jobs, workshop_job_row(job))
                        end
                    end
                    row.jobs_truncated = #b.jobs > MAX_WORKSHOP_JOBS_LISTED
                end
                table.insert(workshops, row)
            else
                local name = words(df.building_type[btype] or 'unknown')
                local group = groups[name]
                if not group then
                    group = {name = name, built = 0, under_construction = 0}
                    groups[name] = group
                    table.insert(group_list, group)
                end
                if is_finished(b) then
                    group.built = group.built + 1
                else
                    group.under_construction = group.under_construction + 1
                end
            end
        end
    end
    table.sort(group_list, function(a, b) return a.name < b.name end)
    table.sort(workshops, function(a, b)
        if a.name ~= b.name then return a.name < b.name end
        return a.id < b.id
    end)
    table.sort(zones, function(a, b) return a.id < b.id end)
    local zone_type_list = {}
    for _, summary in pairs(zone_types) do table.insert(zone_type_list, summary) end
    table.sort(zone_type_list, function(a, b) return a.type < b.type end)

    -- A bed is spoken for when it lies in a bedroom zone with an owner. Beds
    -- in a dormitory or in an unowned bedroom are free for the taking.
    local beds, free_beds, free_bed_count = 0, {}, 0
    for _, bed in ipairs(df.global.world.buildings.other.BED) do
        if is_finished(bed) then
            beds = beds + 1
            local bed_floor = floor_of(ui_z(bed.z))
            bed_floor.beds = bed_floor.beds + 1
            local setting, zone_id = 'no zone', nil
            local assigned = false
            for _, zone in ipairs(sleeping_zones) do
                if zone_contains(zone, bed.x1, bed.y1, bed.z) then
                    zone_id = zone.id
                    if zone.type == df.civzone_type.Dormitory then
                        setting = 'dormitory'
                    elseif zone.assigned_unit_id >= 0 then
                        assigned = true
                    else
                        setting = 'unassigned bedroom'
                    end
                    break
                end
            end
            if not assigned then
                free_bed_count = free_bed_count + 1
                bed_floor.free_beds = bed_floor.free_beds + 1
                table.insert(free_beds, {
                    id = bed.id,
                    position = {x = bed.x1, y = bed.y1, z = ui_z(bed.z)},
                    setting = setting,
                    zone_id = zone_id,
                })
            end
        end
    end
    table.sort(free_beds, function(a, b) return a.id < b.id end)
    local without_bedroom = {}
    for id, unit in pairs(population) do
        if not bedroom_owners[id] then
            table.insert(without_bedroom, {id = id, name = name_of(unit), position = position_of(unit)})
        end
    end
    table.sort(without_bedroom, function(a, b) return a.id < b.id end)
    local floor_list = {}
    for _, floor in pairs(floors) do table.insert(floor_list, floor) end
    table.sort(floor_list, function(a, b) return a.z > b.z end)

    return {
        population = population_count,
        housing = {
            beds = beds,
            bedroom_zones = bedrooms.zones,
            bedrooms_assigned = bedrooms.assigned,
            unhoused_count = #without_bedroom,
            free_bed_count = free_bed_count,
            by_floor = floor_list,
        },
        unhoused = without_bedroom,
        free_beds = free_beds,
        locations = location_list,
        zone_types = zone_type_list,
        zones = zones,
        workshops = workshops,
        buildings = group_list,
    }
end

-- Housing summary with per-floor counts and one paged list: `list` is
-- 'free_beds' (default) or 'unhoused' (citizens without an owned bedroom);
-- `z` (a game-UI z level, or empty) restricts the beds or citizens listed.
local function housing(list, z, offset, limit)
    local data = collect_places()
    z = tonumber(z)
    list = list ~= '' and list or 'free_beds'
    if list ~= 'free_beds' and list ~= 'unhoused' then
        return reply({error = "list must be 'free_beds' or 'unhoused'."})
    end
    local rows = {}
    for _, row in ipairs(data[list]) do
        if type(row) == 'table' then
            local position = rawget(row, 'position')
            if not z or (type(position) == 'table' and rawget(position, 'z') == z) then
                table.insert(rows, row)
            end
        end
    end
    local result = {
        population = data.population,
        summary = data.housing,
        list = list,
        notes = 'Bedroom zones are not listed in list_zones. Citizens without a bedroom may still sleep in a ' ..
            'dormitory. free_beds are finished beds not in an owned bedroom (in a dormitory, an unassigned ' ..
            'bedroom, or outside any zone). Positions use the game UI z level.',
    }
    return reply(paged(result, list, rows, offset, limit))
end

-- Non-bedroom zones, optionally only those whose type contains `type_filter`.
local function list_zones(type_filter, offset, limit, detail, id, z)
    detail = common.list_detail(detail)
    id = common.optional_integer(id, 'id', 0, 2147483647)
    z = common.optional_integer(z, 'z')
    local data = collect_places()
    type_filter = (type_filter or ''):lower()
    local rows = {}
    for _, zone in ipairs(data.zones) do
        if (not id or zone.id == id) and (not z or zone.position.z == z)
            and (type_filter == '' or zone.type:find(type_filter, 1, true)) then
            table.insert(rows, zone)
        end
    end
    local result = {
        zone_types = data.zone_types,
        zone_types_scope = 'fortress',
        detail = detail,
        omitted_fields = detail == 'index'
            and {'area', 'assigned_unit', 'assigned_creature_count'} or {},
        notes = 'zone_types counts every zone including bedrooms; bedroom zones are not listed here (see ' ..
            'get_housing). Area is in tiles; position is the centre with the game UI z level.',
    }
    result = paged(result, 'zones', rows, offset, limit or 10)
    if detail == 'index' then
        for index, zone in ipairs(result.zones) do
            result.zones[index] = {id = zone.id, type = zone.type, name = zone.name,
                location = zone.location, position = zone.position}
        end
    end
    return reply(result)
end

-- Named locations (temples, hospitals, guildhalls...) with zone counts and area.
local function list_locations()
    local locations = {}
    for _, location in ipairs(collect_places().locations) do
        if location.zone_count > 0 then
            table.insert(locations, location)
        end
    end
    return reply({locations = locations,
        notes = 'Only locations with at least one assigned zone are included.'})
end

-- Workshops and furnaces, optionally only those with `name_filter` in their
-- name or only those with queued jobs.
local function list_workshops(name_filter, only_with_jobs, offset, limit)
    local data = collect_places()
    name_filter = name_filter:lower()
    local rows = {}
    for _, workshop in ipairs(data.workshops) do
        if (name_filter == '' or workshop.name:lower():find(name_filter, 1, true))
                and (only_with_jobs ~= 'true' or workshop.job_count > 0) then
            table.insert(rows, workshop)
        end
    end
    return reply(paged({
        notes = 'Job requirement progress is measured in material dimensions, not item counts; quantity_unit identifies the unit. The items_requested/items_delivered/items_remaining fields are legacy aliases of the dimension totals. recipe_summary is a concise raw-reaction summary, not an availability or blocker diagnosis.',
    }, 'workshops', rows, offset, limit))
end

-- Counts of the other building kinds, built and under construction.
local function building_counts()
    return reply({buildings = collect_places().buildings,
        notes = 'Workshops and furnaces are in list_workshops; zones in list_zones and list_locations.'})
end

local MAX_GEOMETRY_PLACES = 50

-- Compact per-level counts assembled from the same player-visible place
-- inventory used by the housing, zone, workshop and stockpile tools.
local function geometry_overview()
    local data = collect_places()
    local levels = {}
    local function level_of(z)
        local level = levels[z]
        if not level then
            level = {
                z = z,
                zones = 0,
                zone_tiles = 0,
                workshops = 0,
                stockpiles = 0,
                stockpile_tiles = 0,
            }
            levels[z] = level
        end
        return level
    end
    for _, floor in ipairs(data.housing.by_floor) do
        local level = level_of(floor.z)
        level.beds = floor.beds
        level.free_beds = floor.free_beds
        level.bedroom_zones = floor.bedroom_zones
    end
    for _, zone in ipairs(data.zones) do
        local level = level_of(zone.position.z)
        level.zones = level.zones + 1
        level.zone_tiles = level.zone_tiles + zone.area
    end
    for _, workshop in ipairs(data.workshops) do
        level_of(workshop.position.z).workshops = level_of(workshop.position.z).workshops + 1
    end
    for _, pile in ipairs(df.global.world.buildings.other.STOCKPILE) do
        local level = level_of(ui_z(pile.z))
        level.stockpiles = level.stockpiles + 1
        level.stockpile_tiles = level.stockpile_tiles + zone_area(pile)
    end
    local rows = {}
    for _, level in pairs(levels) do table.insert(rows, level) end
    table.sort(rows, function(a, b) return a.z > b.z end)
    return reply({
        population = data.population,
        levels = rows,
        notes = 'Counts cover zones, workshops, stockpiles and housing places already visible through the companion tools. '
            .. 'Use get_floor_plan on an individual z level for bounded visible tile geometry.',
    })
end

local function place_category(building)
    local kind = building:getType()
    if kind == df.building_type.Civzone then
        return 'zone', words(df.civzone_type[building.type] or 'unknown')
    elseif kind == df.building_type.Stockpile then
        return 'stockpile', 'stockpile'
    elseif kind == df.building_type.Workshop or kind == df.building_type.Furnace then
        return 'workshop', 'workshop'
    end
    return 'building', words(df.building_type[kind] or 'unknown')
end

-- Player-visible buildings and zones that intersect a bounded area on one
-- UI z level. The compact fixed cap protects the AI turn from dense workshop
-- floors while reporting how many additional rows were omitted.
local function geometry_places(min_x, min_y, max_x, max_y, z)
    min_x, min_y, max_x, max_y, z = tonumber(min_x), tonumber(min_y), tonumber(max_x),
        tonumber(max_y), tonumber(z)
    if not min_x or not min_y or not max_x or not max_y or not z then
        return reply({error = 'Geometry bounds and z must be numbers.'})
    end
    local rows = {}
    for _, building in ipairs(df.global.world.buildings.all) do
        if ui_z(building.z) == z and building.x2 >= min_x and building.x1 <= max_x
                and building.y2 >= min_y and building.y1 <= max_y then
            local category, kind = place_category(building)
            table.insert(rows, {
                id = building.id,
                category = category,
                type = kind,
                name = text(dfhack.buildings.getName(building)),
                finished = is_finished(building),
                bounds = {
                    x1 = building.x1, y1 = building.y1,
                    x2 = building.x2, y2 = building.y2, z = z,
                },
            })
        end
    end
    table.sort(rows, function(a, b)
        if a.category ~= b.category then return a.category < b.category end
        if a.type ~= b.type then return a.type < b.type end
        return a.id < b.id
    end)
    local more = math.max(0, #rows - MAX_GEOMETRY_PLACES)
    while #rows > MAX_GEOMETRY_PLACES do table.remove(rows) end
    return reply({places = rows, more_places = more})
end

local MAX_STOCKPILE_CONTENT_GROUPS = 5

-- Stockpiles: where they are, what they accept, and how full they are, with
-- the largest groups of items they hold. `category` keeps only stockpiles that
-- accept that category (e.g. food, wood, bars_blocks); `name` matches the name.
local function list_stockpiles(category, name, offset, limit, detail, id)
    detail = common.list_detail(detail)
    id = common.optional_integer(id, 'id', 0, 2147483647)
    category = category and category ~= '' and category:lower() or nil
    name = name and name ~= '' and name:lower() or nil
    local rows = {}
    local empty_count = 0
    for _, pile in ipairs(df.global.world.buildings.other.STOCKPILE) do
        local accepts = {}
        for key, on in pairs(pile.settings.flags) do
            if on and type(key) == 'string' then
                table.insert(accepts, key)
            end
        end
        table.sort(accepts)
        local pile_name = dfhack.buildings.getName(pile)
        local accepted = not category
        for _, key in ipairs(accepts) do
            if key == category then
                accepted = true
            end
        end
        if (not id or pile.id == id) and accepted
            and (not name or pile_name:lower():find(name, 1, true)) then
            local contents = dfhack.buildings.getStockpileContents(pile)
            if #contents == 0 then empty_count = empty_count + 1 end
            table.insert(rows, {pile = pile, name = pile_name, accepts = accepts, contents = contents})
        end
    end
    local omitted = detail == 'summary' and {'stockpile_links', 'subfilters'}
        or detail == 'index' and {'stockpile_links', 'subfilters', 'link_counts', 'tiles',
            'tiles_in_use', 'percent_tiles_in_use', 'stacks', 'total_quantity',
            'accepts', 'links_only', 'largest_contents', 'more_item_kinds'} or {}
    local notes = 'Omitted fields were not requested. Existing contents need not match current acceptance settings. Fullness counts occupied tiles, not container capacity. link_counts reports configuration, not availability or pathability; inspect detail full with an exact id for subfilters or routing targets.'
    if detail == 'full' then
        notes = 'tiles_in_use counts tiles holding at least one item; bins, barrels and other containers hold more than one item per tile, so a pile can be full at less than 100%. accepts lists the categories enabled (not every sub-filter). Inorganic and wood material counts exclude category-inapplicable entries, reported as ignored_entries. Restricted stone filters list up to 10 selected_materials, with more_selected_materials reporting omitted names. Existing contents need not match current acceptance settings.'
    end
    local result = paged({detail = detail, omitted_fields = omitted,
        empty_in_selection = empty_count, notes = notes}, 'stockpiles', rows, offset, limit or 10)
    for index, selected in ipairs(result.stockpiles) do
        local pile = selected.pile
        local row = {id = pile.id, name = selected.name,
            x1 = pile.x1, y1 = pile.y1, x2 = pile.x2, y2 = pile.y2, z = ui_z(pile.z)}
        if detail ~= 'index' then
            local tiles = zone_area(pile)
            local occupied, quantity, stacks = {}, 0, 0
            local groups, order = {}, {}
            for _, item in ipairs(selected.contents) do
                stacks = stacks + 1
                local count = item:getStackSize()
                quantity = quantity + count
                occupied[item.pos.x .. ',' .. item.pos.y] = true
                local description = dfhack.items.getDescription(item, 0)
                if not groups[description] then
                    groups[description] = 0
                    table.insert(order, description)
                end
                groups[description] = groups[description] + count
            end
            table.sort(order, function(a, b) return groups[a] > groups[b] end)
            local contents = {}
            for index = 1, math.min(#order, MAX_STOCKPILE_CONTENT_GROUPS) do
                table.insert(contents, {item = order[index], quantity = groups[order[index]]})
            end
            local used = 0
            for _ in pairs(occupied) do used = used + 1 end
            row.tiles = tiles
            row.tiles_in_use = used
            row.percent_tiles_in_use = tiles > 0 and math.floor(100 * used / tiles) or 0
            row.stacks = stacks
            row.total_quantity = quantity
            row.accepts = selected.accepts
            row.links_only = pile.stockpile_flag.use_links_only == true
            row.largest_contents = contents
            row.more_item_kinds = math.max(0, #order - MAX_STOCKPILE_CONTENT_GROUPS)
            if detail == 'full' then
                local accepted_categories = {}
                for _, key in ipairs(selected.accepts) do accepted_categories[key] = true end
                row.stockpile_links = stockpile_links(pile)
                row.subfilters = subfilter_summary(pile.settings, accepted_categories)
            else
                row.link_counts = stockpile_link_counts(pile)
            end
        end
        result.stockpiles[index] = row
    end
    return reply(result)
end

local MAX_DIAGNOSTIC_ORDERS = 3
local MAX_DIAGNOSTIC_WORKSHOPS = 3
local MAX_DIAGNOSTIC_JOBS = 2
local MAX_DIAGNOSTIC_PILES = 3

local function search_value(value, search)
    if type(value) == 'string' then
        return value:lower():find(search, 1, true) ~= nil
    elseif type(value) == 'table' then
        for _, child in pairs(value) do
            if search_value(child, search) then return true end
        end
    end
    return false
end

-- Select against complete source lists before applying any response limits.
local function select_production_rows(workshops, orders, search, workshop_id, order_id)
    local order_matches, job_order_matches = {}, {}
    for _, order in ipairs(orders) do
        if (not order_id or order.id == order_id)
                and (search == '' or search_value(order, search)) then
            order_matches[order.id] = true
        end
    end
    local selected_workshops = {}
    for _, workshop in ipairs(workshops) do
        if not workshop_id or workshop.id == workshop_id then
            local name_matches = search ~= '' and search_value(workshop.name, search)
            local selected_jobs = {}
            for _, job in ipairs(workshop.jobs) do
                if (not order_id or job.order_id == order_id)
                        and (search == '' or name_matches or search_value(job, search)
                            or order_matches[job.order_id]) then
                    table.insert(selected_jobs, job)
                    if job.order_id then job_order_matches[job.order_id] = true end
                end
            end
            local assigned_order = false
            for _, order in ipairs(orders) do
                if order.workshop_id == workshop.id
                        and (not order_id or order.id == order_id)
                        and (search == '' or name_matches or order_matches[order.id]) then
                    assigned_order = true
                    if name_matches then job_order_matches[order.id] = true end
                end
            end
            if #selected_jobs > 0 or assigned_order
                    or (not order_id and (workshop_id or name_matches)) then
                workshop.jobs = selected_jobs
                table.insert(selected_workshops, workshop)
            end
        end
    end
    local selected_orders = {}
    for _, order in ipairs(orders) do
        if (not order_id or order.id == order_id)
                and (not workshop_id or order.workshop_id == workshop_id
                    or job_order_matches[order.id])
                and (search == '' or order_matches[order.id] or job_order_matches[order.id]) then
            table.insert(selected_orders, order)
        end
    end
    return selected_workshops, selected_orders
end

-- The supported predicates narrow candidates only; all other job filters
-- remain unevaluated, and missing material metadata is not treated as a match.
local function requirement_matches_item(requirement, item)
    if requirement.item_type == df.item_type.NONE then
        return nil
    end
    if item.item_type ~= requirement.item_type
            or (requirement.item_subtype ~= -1 and item.subtype ~= requirement.item_subtype)
            or (requirement.mat_type ~= -1 and item.mat_type ~= requirement.mat_type)
            or (requirement.mat_index ~= -1 and item.mat_index ~= requirement.mat_index) then
        return false
    end
    if requirement.reaction_class ~= '' then
        if not item.reaction_classes then return nil end
        return item.reaction_classes[requirement.reaction_class] == true
    end
    return true
end

local function diagnostic_stock(requirements)
    local types, classes = {}, {}
    for _, requirement in ipairs(requirements) do
        if requirement.item_type ~= df.item_type.NONE then
            types[requirement.item_type] = true
            if requirement.reaction_class ~= '' then classes[requirement.item_type] = true end
        end
    end
    local stock = {}
    for _, item in ipairs(df.global.world.items.other.IN_PLAY) do
        local item_type = item:getType()
        if types[item_type] and items.is_stock(item) then
            local x, y, z = dfhack.items.getPosition(item)
            local row = {
                item_type = item_type, subtype = item:getSubtype(),
                mat_type = item:getMaterial(), mat_index = item:getMaterialIndex(),
                quantity = item:getStackSize(), dimension = item:getTotalDimension(),
                forbidden = item.flags.forbid, reserved = item.flags.in_job,
                contained = dfhack.items.getContainer(item) ~= nil,
                x = x, y = y, z = z,
            }
            if classes[item_type] then
                local info = dfhack.matinfo.decode(item)
                if info then
                    row.reaction_classes = {}
                    for _, class in ipairs(info.material.reaction_class) do
                        row.reaction_classes[class.value] = true
                    end
                end
            end
            table.insert(stock, row)
        end
    end
    return stock
end

local function diagnostic_pile_at(piles, cache, item)
    local key = item.x .. ':' .. item.y .. ':' .. item.z
    if cache[key] == nil then
        local found = false
        for _, pile in ipairs(piles) do
            if zone_contains(pile, item.x, item.y, item.z) then
                found = pile
                break
            end
        end
        cache[key] = found
    end
    return cache[key]
end

local function observe_requirement(requirement, stock, piles, pile_cache, input_links)
    if requirement.item_type == df.item_type.NONE then
        return {status = 'unsupported', reason = 'No concrete item type; native category filters are not evaluated.',
            eligibility = 'unknown', pathability = 'unknown'}
    end
    if requirement.mat_type == -1 and requirement.mat_index ~= -1 then
        return {status = 'unsupported', reason = 'Material index without a concrete material type.',
            eligibility = 'unknown', pathability = 'unknown'}
    end
    local result = {
        status = 'candidate_stock', quantity = 0, dimension = 0, stacks = 0,
        eligibility = 'unknown', pathability = 'unknown',
        forbidden_quantity = 0, reserved_quantity = 0, contained_quantity = 0,
        unknown_material_stacks = 0, outside_stockpile_quantity = 0,
        stockpiles = {},
    }
    local by_pile = {}
    for _, item in ipairs(stock) do
        local match = requirement_matches_item(requirement, item)
        if match == nil then
            result.unknown_material_stacks = result.unknown_material_stacks + 1
        elseif match then
            result.quantity = result.quantity + item.quantity
            result.dimension = result.dimension + item.dimension
            result.stacks = result.stacks + 1
            if item.forbidden then result.forbidden_quantity = result.forbidden_quantity + item.quantity end
            if item.reserved then result.reserved_quantity = result.reserved_quantity + item.quantity end
            if item.contained then result.contained_quantity = result.contained_quantity + item.quantity end
            local pile = diagnostic_pile_at(piles, pile_cache, item)
            if pile then
                local row = by_pile[pile.id]
                if not row then
                    row = {
                        id = pile.id, name = text(dfhack.buildings.getName(pile)),
                        position = {x = (pile.x1 + pile.x2) // 2, y = (pile.y1 + pile.y2) // 2, z = ui_z(pile.z)},
                        quantity = 0, dimension = 0,
                        input_link = input_links and input_links[pile.id] == true or nil,
                    }
                    if input_links and not input_links[pile.id] then row.input_link = false end
                    by_pile[pile.id] = row
                    table.insert(result.stockpiles, row)
                end
                row.quantity = row.quantity + item.quantity
                row.dimension = row.dimension + item.dimension
            else
                result.outside_stockpile_quantity = result.outside_stockpile_quantity + item.quantity
            end
        end
    end
    table.sort(result.stockpiles, function(a, b)
        if a.input_link ~= b.input_link then return a.input_link == true end
        if a.quantity ~= b.quantity then return a.quantity > b.quantity end
        return a.id < b.id
    end)
    result.stockpile_count = #result.stockpiles
    while #result.stockpiles > MAX_DIAGNOSTIC_PILES do table.remove(result.stockpiles) end
    result.stockpiles_truncated = result.stockpile_count > #result.stockpiles
    return result
end

-- Returns a compact, explicitly incomplete join of selected production and
-- visible candidate stock. The item scan includes container contents.
local function diagnose_production_block(search, workshop_id, order_id)
    search = (search or ''):lower():match('^%s*(.-)%s*$')
    workshop_id = workshop_id ~= '' and tonumber(workshop_id) or nil
    order_id = order_id ~= '' and tonumber(order_id) or nil
    local counts = work.work_order_stock_counts()
    local orders, native_orders, workshops, native_jobs = {}, {}, {}, {}
    for _, order in ipairs(df.global.world.manager_orders.all) do
        if not order_id or order.id == order_id then
            local row = work.manager_order_row(order, counts)
            native_orders[order.id] = order
            table.insert(orders, row)
        end
    end
    for _, building in ipairs(df.global.world.buildings.all) do
        local kind = building:getType()
        if (kind == df.building_type.Workshop or kind == df.building_type.Furnace)
                and (not workshop_id or building.id == workshop_id) then
            local row = {
                id = building.id, name = text(dfhack.buildings.getName(building)),
                position = {x = (building.x1 + building.x2) // 2,
                    y = (building.y1 + building.y2) // 2, z = ui_z(building.z)},
                finished = is_finished(building), job_count = #building.jobs, jobs = {},
            }
            for _, job in ipairs(building.jobs) do
                if not order_id or job.order_id == order_id then
                    local job_row = workshop_job_row(job)
                    job_row.search_requirements = {}
                    for _, requirement in ipairs(job.job_items.elements) do
                        table.insert(job_row.search_requirements, work.item_requirement_row(
                            requirement, nil, nil, requirement.reagent_index))
                    end
                    native_jobs[job.id] = job
                    table.insert(row.jobs, job_row)
                end
            end
            table.insert(workshops, row)
        end
    end
    table.sort(orders, function(a, b) return a.id < b.id end)
    table.sort(workshops, function(a, b) return a.id < b.id end)
    workshops, orders = select_production_rows(workshops, orders, search, workshop_id, order_id)
    local coverage = {
        workshops = {total_matching = #workshops, included = math.min(#workshops, MAX_DIAGNOSTIC_WORKSHOPS)},
        work_orders = {total_matching = #orders, included = math.min(#orders, MAX_DIAGNOSTIC_ORDERS)},
    }
    for _, value in pairs(coverage) do value.truncated = value.total_matching > value.included end
    while #workshops > MAX_DIAGNOSTIC_WORKSHOPS do table.remove(workshops) end
    while #orders > MAX_DIAGNOSTIC_ORDERS do table.remove(orders) end
    local requirements = {}
    for _, workshop in ipairs(workshops) do
        workshop.matching_job_count = #workshop.jobs
        workshop.jobs_truncated = #workshop.jobs > MAX_DIAGNOSTIC_JOBS
        while #workshop.jobs > MAX_DIAGNOSTIC_JOBS do table.remove(workshop.jobs) end
        for _, job in ipairs(workshop.jobs) do
            job.search_requirements = nil
            for _, requirement in ipairs(native_jobs[job.id].job_items.elements) do
                table.insert(requirements, requirement)
            end
        end
    end
    for _, order in ipairs(orders) do
        order.search_text = nil
        local native = native_orders[order.id]
        if native.items then
            for _, requirement in ipairs(native.items.elements) do
                table.insert(requirements, requirement)
            end
        end
    end
    local stock = diagnostic_stock(requirements)
    local piles = df.global.world.buildings.other.STOCKPILE
    local pile_cache = {}
    local function links_for(id)
        local building = id and df.building.find(id)
        local links = building and building:getStockpileLinks()
        if not links then return nil end
        local ids = {}
        for _, pile in ipairs(links.take_from_pile) do ids[pile.id] = true end
        return ids, links
    end
    local function observe(rows, native, links)
        for _, row in ipairs(rows or {}) do
            row.stock = observe_requirement(native[row.index], stock, piles, pile_cache, links)
        end
    end
    local function diagnostic_links(piles)
        local rows = {}
        for _, pile in ipairs(piles) do
            local row = link_row(pile)
            row.position = {x = (pile.x1 + pile.x2) // 2, y = (pile.y1 + pile.y2) // 2, z = ui_z(pile.z)}
            table.insert(rows, row)
        end
        table.sort(rows, function(a, b) return a.id < b.id end)
        local count = #rows
        while #rows > MAX_DIAGNOSTIC_PILES do table.remove(rows) end
        return rows, count, count > #rows
    end
    for _, workshop in ipairs(workshops) do
        local links, native_links = links_for(workshop.id)
        if native_links then
            workshop.input_stockpiles, workshop.input_stockpile_count, workshop.input_stockpiles_truncated =
                diagnostic_links(native_links.take_from_pile)
            workshop.output_stockpiles, workshop.output_stockpile_count, workshop.output_stockpiles_truncated =
                diagnostic_links(native_links.give_to_pile)
        end
        for _, job in ipairs(workshop.jobs) do
            observe(job.requirements, native_jobs[job.id].job_items.elements, links)
        end
    end
    for _, order in ipairs(orders) do
        local native = native_orders[order.id]
        if native.items then
            observe(order.requirements, native.items.elements, links_for(order.workshop_id))
        end
    end
    return reply({
        search = search ~= '' and search or nil, workshop_id = workshop_id, order_id = order_id,
        workshops = workshops, work_orders = orders, source_coverage = coverage,
        notes = 'Selection scans all orders and workshop jobs before response limits. Requirement stock counts visible IN_PLAY items matching item type, subtype, material fields and reaction class, including container contents; other restrictions are not evaluated. Directly held, trader-flagged, removed and hidden items are excluded, but contents of carried or trader containers may remain. Stockpile location is based on resolved item position, not pile acceptance. input_link records only a direct take-from-pile link. Forbidden and reserved counts describe the item itself and can overlap. Ownership, container restrictions, supply eligibility and pathability are unknown; candidate stock is not proof of availability or a blockage. Quantities are item stack sizes; dimensions are separate and must not be compared as item counts.',
    })
end

local M = {}
M.housing = housing
M.list_zones = list_zones
M.list_locations = list_locations
M.list_workshops = list_workshops
M.building_counts = building_counts
M.geometry_overview = geometry_overview
M.geometry_places = geometry_places
M.list_stockpiles = list_stockpiles
M.diagnose_production_block = diagnose_production_block
M.select_production_rows = select_production_rows
M.requirement_matches_item = requirement_matches_item
M.observe_requirement = observe_requirement
return M
