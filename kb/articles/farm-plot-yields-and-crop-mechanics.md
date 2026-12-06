+++
title = "Farming: Farm Plot Sizing, Yields, and Crop Mechanics"
sources = ["Dwarf Fortress Wiki, Crop, https://dwarffortresswiki.org/index.php?title=Crop&oldid=319196", "Dwarf Fortress Wiki, Farm size calculations, https://dwarffortresswiki.org/index.php?title=Farm+size+calculations&oldid=299261", "Dwarf Fortress Wiki, Farming, https://dwarffortresswiki.org/index.php?title=Farming&oldid=319185", "Dwarf Fortress Wiki, Planter, https://dwarffortresswiki.org/index.php?title=Planter&oldid=308110", "Dwarf Fortress Wiki, Seed, https://dwarffortresswiki.org/index.php?title=Seed&oldid=315952", "Dwarf Fortress Wiki, Soil, https://dwarffortresswiki.org/index.php?title=Soil&oldid=321374"]
keywords = []
+++

Each farm plot tile uses one seed and yields 1–6 plants unfertilized (averaging
~3.17 for a Legendary+10 Planter, 1 for an unskilled planter) or 1–10 when
fertilized with potash (averaging ~5.17 at Legendary+10, ~3 unskilled). Yield
depends on the planter's skill at planting, not harvesting. Underground plots in
natural soil layers outside caverns suffer a 75% yield penalty (minimum 1) even
if muddied; muddied stone and cavern mud have no penalty. Fertilizing requires
floor(plot_size / 4) + 1 potash per season before maturity, making 4n - 1 sizes
(e.g., 1×3, 3×5) most potash-efficient.

Dwarves consume about 2 food and 5 drink per season (28 units/year). Brewing,
processing quarry bushes to leaves, and processing sweet pods to syrup each
quintuple (×5) stack size, whereas milling does not. Plump helmets, pig tails,
and standard above-ground crops mature in 25 days (30,000 ticks; up to 3
harvests/season), while cave wheat, sweet pods, quarry bushes, and dimple cups
take ~41.7 days (50,000 ticks; up to 2/season).

Because of the ×5 processing multiplier, a fully utilized, fertilized 3×3 plump
helmet plot growing year-round can produce up to ~2,700 drinks/year (supporting
~95 dwarves), and a 5×5 plot up to ~7,500. In practice, multiple small plots
(2×2 to 4×4, commonly 3×3) are recommended because each plot grows only one crop
per season, novice planters yield less, and forts need drink variety, textiles,
and dyes.

Cooking plants or using them in a dyer's shop leaves no seeds; eating raw,
brewing, milling, and farmer's workshop processing recover seeds up to the
default cap (200 per species, 3,000 total). Crop eligibility depends on biome
and whether tiles are Subterranean or Above Ground (permanent light history, not
Inside/Outside); plots mixing both will not plant fully.

Farm output can feed several industries at once. In particular, fiber crops
support the [textile chain](./textile-industry.md), while plants may also be
wanted for food, drink, or dye. Balance crop selection and processing against
those competing uses instead of treating all harvests as food.
