local common = require('dfcompanion.internal.common')
local utils = require('utils')
local json = common.json
local text = common.text
local format_date = common.format_date

-- Parses "YYYY-MM-DD" or "YYYY-MM-DD:T" into a tick count since year 0.
-- A date without ticks covers the whole day: it maps to the start of the day
-- for a lower bound and to the end of the day for an upper bound.
local function parse_date(s, is_upper)
    local y, m, d, t = tostring(s):match('^(%d+)-(%d+)-(%d+):(%d+)$')
    if not y then
        y, m, d = tostring(s):match('^(%d+)-(%d+)-(%d+)$')
    end
    if not y then
        error('Invalid game date "' .. tostring(s) .. '"; expected YYYY-MM-DD or YYYY-MM-DD:T.')
    end
    y, m, d = tonumber(y), tonumber(m), tonumber(d)
    if m < 1 or m > 12 or d < 1 or d > 28 then
        error('Invalid game date "' .. s .. '": month must be 1-12 and day 1-28.')
    end
    local base = y * 403200 + (m - 1) * 33600 + (d - 1) * 1200
    if t then
        return base + tonumber(t)
    end
    return is_upper and base + 1199 or base
end

-- Coarse announcement categories. The first rule whose pattern matches the
-- announcement_type name wins; anything unmatched is "other".
local CATEGORY_RULES = {
    {'death', {'DEATH', 'SLAIN', 'KILL', 'MISSING'}},
    {'combat', {'AMBUSH', 'SIEGE', 'INVASION', 'ATTACK', 'COMBAT', 'HUNTING', 'STEALS', 'MEGABEAST', 'FORGOTTEN_BEAST', 'TITAN', 'NIGHT_CREATURE', 'DEMON'}},
    {'mood', {'MOOD', 'BERSERK', 'TANTRUM', 'MELANCHOLY', 'STRESS', 'INSANE'}},
    {'arrivals', {'MIGRANT', 'GUEST', 'LIAISON', 'CARAVAN', 'MERCHANT', 'ARRIVAL', 'VISITOR', 'DIPLOMAT'}},
    {'jobs', {'CANCEL', 'SUSPENDED', 'QUOTA', 'MASTERPIECE', 'ARTIFACT', 'JOB'}},
    {'mining', {'STRUCK', 'FEATURE_DISCOVERY', 'DIG_', 'CAVE_IN', 'CAVEIN', 'FLOOD'}},
    {'population', {'BIRTH', 'GROWS_UP', 'CITIZEN', 'PROFESSION', 'RECRUIT', 'POSITION', 'ELECTION', 'GUILD', 'NOBLE', 'MANDATE', 'REACHED_PEAK'}},
    {'environment', {'WEATHER', 'SEASON', 'EVAPORATE', 'MIST'}},
}
local CATEGORY_NAMES = {other = true}
for _, rule in ipairs(CATEGORY_RULES) do
    CATEGORY_NAMES[rule[1]] = true
end

local URGENT_ANNOUNCEMENT_TYPES = {
['ACTIVITY_SECTION_CHANGE']=true,['ADVENTURE_INTRO']=true,['ADV_AWAKEN']=true,
['ADV_CREATURE_DEATH']=true,['ADV_REACTION_PRODUCTS']=true,['ADV_SLEEP_INTERRUPTED']=true,
['ALREADY_SEARCHED_AREA']=true,['AMBUSH_AMBUSHER']=true,['AMBUSH_AMBUSHER_NATURE']=true,
['AMBUSH_DEFENDER']=true,['AMBUSH_HERO']=true,['AMBUSH_INCAPACITATED']=true,
['AMBUSH_INJURED']=true,['AMBUSH_MISCHIEVOUS']=true,['AMBUSH_OTHER']=true,
['AMBUSH_RESIDENT']=true,['AMBUSH_SNATCHER']=true,['AMBUSH_SNATCHER_SUPPORT']=true,
['AMBUSH_THIEF']=true,['AMBUSH_THIEF_SUPPORT']=true,['AMBUSH_THIEF_SUPPORT_NATURE']=true,
['AMBUSH_THIEF_SUPPORT_SKULKING']=true,['BANDIT_EMPTY_CONTAINER']=true,['BANDIT_GRAB_ITEM']=true,
['BARTENDER_SLACKING']=true,['BEAST_AMBUSH']=true,['BEGIN_ACTIVITY']=true,['BERSERK_CITIZEN']=true,
['BLOCK_FIRE']=true,['BODY_TRANSFORMATION']=true,['BREAK_GRIP']=true,['BREATHE_FIRE']=true,
['BUILDING_DESTROYED_OR_TOPPLED']=true,['BUILDING_TOPPLED_BY_GHOST']=true,
['CANNOT_CHOP_TREE']=true,['CANNOT_CLIMB']=true,['CANNOT_CONSTRUCT']=true,['CANNOT_JUMP']=true,
['CANNOT_MAKE_CAMPFIRE']=true,['CANNOT_MOUNT']=true,['CANNOT_REST']=true,['CANNOT_SET_FIRE']=true,
['CANNOT_SPEAK']=true,['CANNOT_STAND']=true,['CAUGHT_IN_FLAMES']=true,['CAUGHT_IN_WEB']=true,
['CAVE_COLLAPSE']=true,['CHOP_TREE']=true,['CITIZEN_DEATH']=true,['CITIZEN_LOST_TO_STRESS']=true,
['CITIZEN_MISSING']=true,['CITIZEN_SNATCHED']=true,['CITIZEN_STUCK']=true,['CITIZEN_TANTRUM']=true,
['COMBAT_BLOCK']=true,['COMBAT_CHARGE_ATTACKER_BOUNCE_BACK']=true,['COMBAT_CHARGE_ATTACKER_TUMBLES']=true,
['COMBAT_CHARGE_COLLISION']=true,['COMBAT_CHARGE_DEFENDER_KNOCKED_OVER']=true,['COMBAT_CHARGE_DEFENDER_TUMBLES']=true,
['COMBAT_CHARGE_MANAGE_STOP']=true,['COMBAT_CHARGE_OBSTACLE_SLAM']=true,['COMBAT_CHARGE_RUSH_BY']=true,
['COMBAT_CHARGE_TANGLE_TOGETHER']=true,['COMBAT_CHARGE_TANGLE_TUMBLE']=true,['COMBAT_COUNTERSTRIKE']=true,
['COMBAT_DODGE']=true,['COMBAT_EVENT_ATTACK_INTERRUPTED']=true,['COMBAT_EVENT_ENRAGED']=true,
['COMBAT_EVENT_KNOCKED_OUT']=true,['COMBAT_EVENT_LATCH_BP']=true,['COMBAT_EVENT_LATCH_GENERAL']=true,
['COMBAT_EVENT_NAUSEATED']=true,['COMBAT_EVENT_PROPELLED_AWAY']=true,['COMBAT_EVENT_STUCKIN']=true,
['COMBAT_EVENT_STUNNED']=true,['COMBAT_EVENT_WINDED']=true,['COMBAT_GRAB_TEAR']=true,
['COMBAT_JUMP_DODGE_PROJ']=true,['COMBAT_JUMP_DODGE_STRIKE']=true,['COMBAT_LET_ITEM_DROP']=true,
['COMBAT_PARRY']=true,['COMBAT_START_CHARGE']=true,['COMBAT_STRIKE_DETAILS']=true,['COMBAT_STRIKE_DETAILS_2']=true,
['COMBAT_SURPRISE_CHARGE']=true,['COMBAT_TWIST_WEAPON']=true,['COMBAT_WRESTLE_ADJUST_GRIP']=true,
['COMBAT_WRESTLE_CATCH_ATTACK']=true,['COMBAT_WRESTLE_CHOKEHOLD']=true,['COMBAT_WRESTLE_LOCK']=true,
['COMBAT_WRESTLE_RELEASE_CHOKE']=true,['COMBAT_WRESTLE_RELEASE_GRIP']=true,['COMBAT_WRESTLE_RELEASE_LATCH']=true,
['COMBAT_WRESTLE_RELEASE_LOCK']=true,['COMBAT_WRESTLE_STRANGLE_KO']=true,['COMBAT_WRESTLE_STRUGGLE']=true,
['COMBAT_WRESTLE_TAKEDOWN']=true,['COMBAT_WRESTLE_THROW']=true,['COMPOSITION_COMPLETE']=true,
['COMPOSITION_FAILED']=true,['CONCLUDE_ACTIVITY']=true,['CONFLICT_CONVERSATION']=true,
['CONSUME_FAILURE']=true,['COUGH_BLOOD']=true,['CREATURE_SOUND']=true,['CREATURE_STEALS_OBJECT']=true,
['CREATURE_STUCK']=true,['CRIME_WITNESS_HANDOFF']=true,['CRIME_WITNESS_ITEM_MISSING']=true,
['CRIME_WITNESS_ITEM_MOVED']=true,['CRIME_WITNESS_STOLEN']=true,['CURIOUS_GUZZLER']=true,
['CURRENT_DATE']=true,['CURRENT_SMELL']=true,['CURRENT_TEMPERATURE']=true,['CURRENT_WEATHER']=true,
['DAWN_BREAKS']=true,['DEITY_CURSE']=true,['DEITY_PRONOUNCEMENT']=true,['DIG_CANCEL_DAMP']=true,
['DIG_CANCEL_WARM']=true,['DIPLOMAT_LEFT_UNHAPPY']=true,['DISMOUNT']=true,['DODGE_FLYING_OBJECT']=true,
['DRAW_ITEM']=true,['DRINK_ITEM']=true,['DROP_ITEM']=true,['EAT_ITEM']=true,['EMBRACE']=true,
['EMERGENCY_TACTICAL_CONTROL']=true,['EMPTY_CONTAINER']=true,['ENDGAME_EVENT_1']=true,
['ENDGAME_EVENT_1B']=true,['ENDGAME_EVENT_2']=true,['EXHAUSTION']=true,['FAILED_DISMOUNT']=true,
['FAILED_MOUNT']=true,['FAIL_TO_GRAB_SURFACE']=true,['FALL_OVER']=true,['FAREWELL_HELPER']=true,
['FEATURE_DISCOVERY']=true,['FLAME_HIT']=true,['FLOUNDER_IN_LIQUID']=true,['FOOD_WARNING']=true,
['FOUND_TRAP']=true,['FREE_FROM_WEB']=true,['GAIN_SITE_CONTROL']=true,['GHOST_ATTACK']=true,
['HASTY_MONARCH']=true,['INTERACTION_ACTOR']=true,['INTERACTION_TARGET']=true,['LEARNED_ART_FORM']=true,
['LEARNED_WRITTEN_CONTENT']=true,['LOSE_HOLD_OF_ITEM']=true,['LOSE_HOLD_OF_SURFACE']=true,
['MADE_CAMPFIRE']=true,['MAT_BREATH']=true,['MECHANISM_SOUND']=true,['MEGABEAST_ARRIVAL']=true,
['MIDDLE_OF_ACTIVITY']=true,['MISCHIEF_CAGE']=true,['MISCHIEF_CHAIN']=true,['MISCHIEF_LEVER']=true,
['MISCHIEF_PLATE']=true,['MONARCH_ARRIVAL']=true,['MOUNT']=true,['MOUNTAINHOME']=true,
['MOVED_OUT_OF_RANGE']=true,['MUST_UNRETRACT_FIRST']=true,['NAMED_RESIDENT_CREATURE']=true,
['NIGHTFALL']=true,['NIGHT_ATTACK_ENDS']=true,['NIGHT_ATTACK_STARTS']=true,['NIGHT_ATTACK_TRAVEL']=true,
['NOON']=true,['NOTHING_TO_EXAMINE']=true,['NOTHING_TO_INTERACT']=true,['NOTHING_TO_PICK_UP']=true,
['NOT_STUNNED']=true,['NO_BREAK_GRIP']=true,['NO_GRASP_FOR_PICKUP']=true,['NO_GRASP_TO_DRAW_ITEM']=true,
['NO_INV_TO_CONTAIN']=true,['NO_INV_TO_DROP']=true,['NO_INV_TO_EAT']=true,['NO_INV_TO_FIRE']=true,
['NO_INV_TO_REMOVE']=true,['NO_INV_TO_THROW']=true,['NO_INV_TO_WEAR']=true,['NO_ITEM_TO_STRAP']=true,
['NO_TRACKS']=true,['OVERCOME_PARALYSIS']=true,['PAIN_KO']=true,['PARALYZED']=true,
['PERFORMANCE_START_FAILURE']=true,['PERFORMER_UPDATE']=true,['PET_DEATH']=true,['PET_MISSING']=true,
['PICK_UP_ITEM']=true,['POSSESSED_TANTRUM']=true,['POWER_LEARNED']=true,['PULL_OUT_DROP']=true,
['PUSH_ITEM']=true,['PUT_INTO_CONTAINER']=true,['PUT_ON_ITEM']=true,['REGAIN_CONSCIOUSNESS']=true,
['REORGANIZE_POSSESSIONS']=true,['RESOLVE_SHARED_ITEMS']=true,['SATISFIED_MONARCH']=true,
['SEARCH_FOUND_NOTHING']=true,['SEARCH_FOUND_SOMETHING']=true,['SERVICE_ORDER_DELIVERY']=true,
['SET_FIRE']=true,['SHOOT_WEB']=true,['SIMPLE_ANIMAL_ACTION']=true,['SITE_PRESENT']=true,
['SKIP_ON_LIQUID']=true,['STAND_UP']=true,['STRANGE_CLOUD']=true,['STRANGE_MOOD']=true,
['STRANGE_RAIN_SNOW']=true,['STRAP_ITEM']=true,['STRESSED_CITIZEN']=true,['TAKE_OFF_ITEM']=true,
['TAKE_OUT_OF_CONTAINER']=true,['TRAINING_FULL_REVERSION']=true,['TRAVEL_COMPLAINT']=true,
['TRAVEL_SITE_BUMP']=true,['TRAVEL_SITE_DISCOVERY']=true,['TRIGGER_WEB']=true,['UNDEAD_ATTACK']=true,
['UNIT_PROJECTILE_SLAM']=true,['UNIT_PROJECTILE_SLAM_BLOW_APART']=true,['UNIT_PROJECTILE_SLAM_INTO_UNIT']=true,
['UNUSED_0001']=true,['UNUSED_0002']=true,['UNUSED_50']=true,['VOMIT']=true,['VOMIT_BLOOD']=true,
['WEREBEAST_ARRIVAL']=true,['YOU_BUILDING_INTERACTION']=true,['YOU_DRAW_ITEM']=true,
['YOU_FEED_ON_SUCKEE']=true,['YOU_ITEM_INTERACTION']=true,['YOU_STRAP_ITEM']=true,
['YOU_TEMPERATURE_EFFECTS']=true,['YOU_UNYIELDED']=true,['YOU_YIELDED']=true,
}

local STATUS_ENABLED = 'DFCompanion: announcement forwarding enabled.'
local STATUS_DISABLED = 'DFCompanion: announcement forwarding disabled.'

local function is_companion_status(report)
    return report.type == df.announcement_type.REACHED_PEAK
        and (report.text == STATUS_ENABLED or report.text == STATUS_DISABLED)
end

local function category_of(type_name)
    for _, rule in ipairs(CATEGORY_RULES) do
        for _, pattern in ipairs(rule[2]) do
            if type_name:find(pattern, 1, true) then
                return rule[1]
            end
        end
    end
    return 'other'
end

-- An announcement in the format returned by the announcement tools:
-- {id, date, type, category, text}.
local function report_entry(r)
    local type_name = is_companion_status(r) and 'DFCOMPANION_STATUS'
        or df.announcement_type[r.type] or tostring(r.type)
    return {
        id = r.id,
        date = format_date(r.year, r.time),
        type = type_name,
        category = category_of(type_name),
        text = text(r.text),
    }
end

-- Announcements, oldest first, as JSON: {total_matching, latest_id, reports =
-- [{id, date, type, category, text}]}. Arguments: limit, from, to, category,
-- since_id, until_id (strings; "" means unbounded/any). Selects announcements
-- within the inclusive from/to range, the category, and the report ids
-- since_id < id <= until_id. Returns the newest `limit` matches, or, when
-- since_id is given, the oldest `limit` matches so that repeated calls using
-- the last returned id as since_id page forward without gaps. latest_id is the
-- id of the newest report of any kind.
local function recent_reports(limit, from, to, category, since_id, until_id)
    limit = tonumber(limit)
    if category == '' then
        category = nil
    end
    if category and not CATEGORY_NAMES[category] then
        error('Unknown category "' .. category .. '".')
    end
    local low = (from and from ~= '') and parse_date(from, false) or nil
    local high = (to and to ~= '') and parse_date(to, true) or nil
    since_id = (since_id and since_id ~= '') and tonumber(since_id) or nil
    until_id = (until_id and until_id ~= '') and tonumber(until_id) or nil
    local reports = df.global.world.status.reports
    local picked, total = {}, 0
    local forward = since_id ~= nil
    local first, last, step = #reports - 1, 0, -1
    if forward then
        first, last, step = 0, #reports - 1, 1
    end
    for i = first, last, step do
        local r = reports[i]
        if r.flags.announcement then
            local when = r.year * 403200 + r.time
            if (not low or when >= low) and (not high or when <= high)
                and (not since_id or r.id > since_id) and (not until_id or r.id <= until_id) then
                local entry = report_entry(r)
                if not category or entry.category == category then
                    total = total + 1
                    if #picked < limit then
                        table.insert(picked, entry)
                    end
                end
            end
        end
    end
    local ordered = picked
    if not forward then
        ordered = {}
        for i = #picked, 1, -1 do
            table.insert(ordered, picked[i])
        end
    end
    local latest_id = #reports > 0 and reports[#reports - 1].id or nil
    return json.encode({total_matching = total, latest_id = latest_id, reports = ordered},
        {pretty = false})
end

local M = {}
M.report_entry = report_entry
M.recent_reports = recent_reports
M.is_companion_status = is_companion_status

function M.companion_status_text(enabled)
    return enabled and STATUS_ENABLED or STATUS_DISABLED
end

function M.is_urgent_announcement(report)
    if not report.flags.announcement then return false end
    if is_companion_status(report) then return true end
    local type_name = df.announcement_type[report.type] or tostring(report.type)
    return URGENT_ANNOUNCEMENT_TYPES[type_name] == true
end

function M.latest_urgent_announcement_id()
    local reports = df.global.world.status.reports
    for i = #reports - 1, 0, -1 do
        if M.is_urgent_announcement(reports[i]) then
            return tostring(reports[i].id)
        end
    end
    return ''
end

-- Scans a bounded number of reports, returning IDs rather than report text.
function M.poll_urgent_announcements(since_id)
    if since_id == '' then since_id = nil end
    if since_id ~= nil then
        since_id = tonumber(since_id)
        if not since_id or since_id < 0 or since_id % 1 ~= 0 then
            error('Invalid announcement cursor.')
        end
    end
    local reports = df.global.world.status.reports
    local count = #reports
    local newest_id = count > 0 and reports[count - 1].id or nil
    local oldest_id = count > 0 and reports[0].id or nil
    local first = 0
    if since_id then
        local _, found, index = utils.binsearch(reports, since_id, 'id')
        first = found and index + 1 or index
    end

    local ids, scanned, last_scanned = {}, 0, nil
    local i = first
    while i < count do
        local report = reports[i]
        scanned = scanned + 1
        last_scanned = report.id
        if M.is_urgent_announcement(report) then table.insert(ids, report.id) end
        i = i + 1
        if scanned >= 256 or #ids >= 50 then break end
    end
    return {
        ids = ids,
        last_scanned_id = last_scanned,
        newest_id = newest_id,
        oldest_id = oldest_id,
        has_more = i < count,
        retention_gap = since_id ~= nil and oldest_id ~= nil and since_id < oldest_id,
    }
end

local function announcement_reports(limit, from, to, category, since_id, until_id, before_id,
                                    urgent, oldest_first)
    limit = tonumber(limit)
    if category == '' then category = nil end
    if category and not CATEGORY_NAMES[category] then
        error('Unknown category "' .. category .. '".')
    end
    local low = (from and from ~= '') and parse_date(from, false) or nil
    local high = (to and to ~= '') and parse_date(to, true) or nil
    since_id = (since_id and since_id ~= '') and tonumber(since_id) or nil
    until_id = (until_id and until_id ~= '') and tonumber(until_id) or nil
    before_id = (before_id and before_id ~= '') and tonumber(before_id) or nil
    local reports = df.global.world.status.reports
    local oldest_retained_id = #reports > 0 and reports[0].id or nil
    local retention_gap
    if urgent ~= nil then
        if not since_id or not oldest_retained_id then
            retention_gap = 'unknown'
        elseif since_id < oldest_retained_id then
            retention_gap = 'possible'
        else
            retention_gap = 'not_detected'
        end
    end
    local first, last = 0, #reports - 1
    if since_id then
        local _, found, position = utils.binsearch(reports, since_id, 'id')
        first = found and position + 1 or position
    end
    if until_id then
        local _, found, position = utils.binsearch(reports, until_id, 'id')
        last = found and position or position - 1
    end
    if before_id then
        local _, _, position = utils.binsearch(reports, before_id, 'id')
        last = math.min(last, position - 1)
    end
    if first > last then
        return json.encode({
            total_matching = 0,
            latest_id = nil,
            oldest_id = nil,
            has_more = false,
            reports = {},
            oldest_retained_id = oldest_retained_id,
            retention_gap = retention_gap,
        }, {pretty = false})
    end
    local picked, total = {}, 0
    if oldest_first == nil then
        oldest_first = since_id ~= nil or (category == nil and (from == nil or from == ''))
    end
    local step = oldest_first and 1 or -1
    local start_index = oldest_first and first or last
    local end_index = oldest_first and last or first
    for i = start_index, end_index, step do
        local r = reports[i]
        if r.flags.announcement then
            local is_urgent = M.is_urgent_announcement(r)
            if urgent == nil or is_urgent == urgent then
                local when = r.year * 403200 + r.time
                if (not low or when >= low) and (not high or when <= high)
                    and (not since_id or r.id > since_id)
                    and (not until_id or r.id <= until_id)
                    and (not before_id or r.id < before_id) then
                    local entry = report_entry(r)
                    if not category or entry.category == category then
                        total = total + 1
                        if #picked < limit then table.insert(picked, entry) end
                    end
                end
            end
        end
    end
    local latest_id = #picked > 0 and (oldest_first and picked[#picked].id or picked[1].id) or nil
    local oldest_id = #picked > 0 and (oldest_first and picked[1].id or picked[#picked].id) or nil
    return json.encode({
        total_matching = total,
        latest_id = latest_id,
        oldest_id = oldest_id,
        has_more = total > #picked,
        reports = picked,
        oldest_retained_id = oldest_retained_id,
        retention_gap = retention_gap,
    }, {pretty = false})
end

M.next_urgent_announcements = function(limit, since_id)
    return announcement_reports(limit, nil, nil, nil, since_id, nil, nil, true, true)
end
M.next_mundane_announcements = function(limit, since_id)
    return announcement_reports(limit, nil, nil, nil, since_id, nil, nil, false, true)
end
M.recent_announcements = function(limit, from, to, category, since_id, until_id, before_id)
    return announcement_reports(
        limit, from, to, category, since_id, until_id, before_id, nil, false)
end
return M
