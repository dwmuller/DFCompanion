local work = reqscript('internal/dfcompanion/work')

local function condition(comparison, threshold)
    return {
        compare_type = df.logic_condition_type[comparison], compare_val = threshold,
        item_type = df.item_type.FOOD, item_subtype = -1,
        mat_type = -1, mat_index = -1,
        flags1 = {}, flags2 = {}, flags3 = {}, flags4 = 0, flags5 = 0,
        reaction_class = '', has_material_reaction_product = '',
        metal_ore = -1, min_dimension = -1, contains = {}, reaction_id = -1,
        has_tool_use = df.tool_uses.NONE, dye_color = -1,
    }
end

local counts = {}
work.add_stock_count(counts, df.item_type.FOOD, '1:2', 4, false)
work.add_stock_count(counts, df.item_type.FOOD, '1:2', 3, true)
work.add_stock_count(counts, df.item_type.FOOD, '1:3', 2, false)

for _, case in ipairs({
    {'AtLeast', 9, true}, {'AtMost', 9, true}, {'GreaterThan', 9, false},
    {'LessThan', 9, false}, {'Exactly', 9, true}, {'Not', 9, false},
    {'AtLeast', 10, false}, {'AtMost', 8, false}, {'GreaterThan', 8, true},
    {'LessThan', 10, true}, {'Exactly', 10, false}, {'Not', 10, true},
}) do
    local result = work.evaluate_item_condition(condition(case[1], case[2]), counts)
    assert(result.status == 'observed_stock' and result.current_value == 9
        and result.unit == 'items' and result.comparison_satisfied == case[3])
end

local filtered = condition('LessThan', 5)
filtered.mat_type, filtered.mat_index = 1, 2
filtered.flags1.unrotten = true
filtered.reaction_id = 1
local result = work.evaluate_item_condition(filtered, counts)
assert(result.current_value == 4 and result.comparison_satisfied)

local empty = condition('LessThan', 50)
empty.item_type = df.item_type.BAR
empty.mat_type, empty.mat_index = 0, 8
result = work.evaluate_item_condition(empty, counts)
assert(result.current_value == 0 and result.comparison_satisfied)

local meal = {job_type = df.job_type.PrepareMeal, reaction_name = ''}
assert(work.condition_role(meal, condition('LessThan', 50)) == 'output')
local iron = condition('AtLeast', 4)
iron.item_type, iron.mat_type, iron.mat_index = df.item_type.BAR, 0, 0
local steel = {
    job_type = df.job_type.CustomReaction, reaction_name = '',
    items = {elements = {iron}},
}
assert(work.condition_role(steel, iron) == 'input')
meal.items = {elements = {condition('LessThan', 50)}}
assert(work.condition_role(meal, condition('LessThan', 50)) == 'unknown')

for _, change in ipairs({
    function(c) c.flags1.cookable = true end,
    function(c) c.flags4 = 1 end,
    function(c) c.reaction_class = 'FLUX' end,
    function(c) c.contains = {0} end,
    function(c) c.item_subtype = 0 end,
    function(c) c.mat_type = 0 end,
    function(c) c.dye_color = 0 end,
    function(c) c.compare_type = df.logic_condition_type.NONE end,
}) do
    local unsupported = condition('AtLeast', 1)
    change(unsupported)
    result = work.evaluate_item_condition(unsupported, counts)
    assert(result.status == 'unevaluated' and result.reason
        and result.current_value == nil and result.comparison_satisfied == nil)
end

print('work order condition tests passed')
