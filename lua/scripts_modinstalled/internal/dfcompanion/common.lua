--@ module = true
json = require('json')

U = dfhack.units

STRESS_NAMES = {
    [0] = 'miserable', 'very unhappy', 'unhappy', 'fine', 'content', 'happy', 'ecstatic',
}

function text(s)
    return s and dfhack.df2utf(s) or ''
end

function name_of(unit)
    return text(dfhack.translation.translateName(U.getVisibleName(unit)))
end

function ui_z(z)
    return z + df.global.world.map.region_z - 100
end

-- A tile is visible to the Companion only if Dwarf Fortress does not mark it
-- hidden. Missing map data is treated as hidden rather than disclosed.
function tile_is_visible(x, y, z)
    if not x or not y or not z then
        return false
    end
    local flags = dfhack.maps.getTileFlags(x, y, z)
    return flags and not flags.hidden
end

function position_of(unit)
    local x, y, z = dfhack.units.getPosition(unit)
    if not x or x < 0 then
        return nil
    end
    return {x = x, y = y, z = ui_z(z)}
end

function sex_of(unit)
    if U.isFemale(unit) then
        return 'female'
    elseif U.isMale(unit) then
        return 'male'
    end
    return nil
end

function z_offset()
    return tostring(ui_z(0))
end

function words(name)
    return (name:gsub('(%l)(%u)', '%1 %2'):lower())
end

function snake(name)
    return (name:gsub('(%l)(%u)', '%1_%2'):lower())
end

function enum_key(name)
    return name:gsub('(%l)(%u)', '%1_%2'):lower()
end

function labor_name(id)
    local attr = df.unit_labor.attrs[id]
    local name = attr and attr.caption or df.unit_labor[id] or tostring(id)
    return name:gsub('(%l)(%u)', '%1_%2')
        :gsub('[^%w]+', '_'):gsub('^_+', ''):gsub('_+$', ''):lower()
end

function normalize_labor_filter(labor)
    return (labor or ''):lower():gsub('[^%w]+', '_')
        :gsub('^_+', ''):gsub('_+$', '')
end

function find_labor_id(name)
    for id = math.max(0, df.unit_labor._first_item), df.unit_labor._last_item do
        if labor_name(id) == name then return id end
    end
end

function unit_name_by_id(id)
    local unit = id and id >= 0 and df.unit.find(id)
    return unit and name_of(unit) or nil
end

-- Emits the sortable game time that DFCompanion parses (see src/df_time.rs and
-- the "Game time" knowledge article): YYYYY-MM-DDFHH:MM:SS. A tick is 72
-- game-seconds, so the seconds field only ever reads :00, :12, :24, :36 or :48.
function format_date(year, tick_in_year)
    local seconds = tick_in_year % 1200 * 72
    return string.format('%05d-%02d-%02dF%02d:%02d:%02d', year,
        tick_in_year // 33600 + 1, tick_in_year % 33600 // 1200 + 1,
        seconds // 3600, seconds % 3600 // 60, seconds % 60)
end

function is_finished(building)
    return building:getBuildStage() >= building:getMaxBuildStage()
end

function zone_area(zone)
    local room = zone.room
    if room.extents and room.width > 0 and room.height > 0 then
        local count = 0
        for i = 0, room.width * room.height - 1 do
            if room.extents[i] ~= 0 then count = count + 1 end
        end
        return count
    end
    return (zone.x2 - zone.x1 + 1) * (zone.y2 - zone.y1 + 1)
end

function zone_contains(zone, x, y, z)
    if zone.z ~= z or x < zone.x1 or x > zone.x2 or y < zone.y1 or y > zone.y2 then
        return false
    end
    local room = zone.room
    if room.extents and room.width > 0 and room.height > 0 then
        return room.extents[(y - room.y) * room.width + (x - room.x)] ~= 0
    end
    return true
end

function set_flags(flags)
    local names = {}
    for name, on in pairs(flags) do
        if on then table.insert(names, tostring(name)) end
    end
    table.sort(names)
    return names
end

function inventory_item_type(item)
    return df.item_type[item:getType()] or 'NONE'
end

function inventory_item_wear(item)
    return item.getWear and item:getWear() or 0
end

local MAX_PLACES_PAGE_SIZE = 50

function list_detail(detail)
    detail = detail or 'summary'
    if detail ~= 'index' and detail ~= 'summary' and detail ~= 'full' then
        error('detail must be index, summary or full.')
    end
    return detail
end

function optional_integer(value, name, minimum, maximum)
    if value == nil or value == '' then return nil end
    local number = tonumber(value)
    if not number or number % 1 ~= 0
        or (minimum and number < minimum) or (maximum and number > maximum) then
        error('Invalid ' .. name .. ' integer.')
    end
    return number
end

function paged(result, key, list, offset, limit)
    offset = tonumber(offset) or 0
    limit = math.min(tonumber(limit) or 25, MAX_PLACES_PAGE_SIZE)
    local page = {}
    for i = offset + 1, math.min(offset + limit, #list) do
        table.insert(page, list[i])
    end
    result[key] = page
    result.total_matching = #list
    result.offset = offset
    if offset + #page < #list then
        result.next_offset = offset + #page
    end
    return result
end

function reply(data)
    return json.encode(data, {pretty = false})
end
