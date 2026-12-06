+++
title = "Metalworking industry: ore, bars, fuel, and finished goods"
sources = ["Dwarf Fortress Wiki, Metal industry, https://dwarffortresswiki.org/index.php/Metal_industry", "Dwarf Fortress Wiki, Smelter, https://dwarffortresswiki.org/index.php/Smelter", "Dwarf Fortress Wiki, Metalsmith's forge, https://dwarffortresswiki.org/index.php/Metalsmith%27s_forge", "Dwarf Fortress Wiki, Steel, https://dwarffortresswiki.org/index.php/Steel", "Dwarf Fortress Wiki, Pig iron, https://dwarffortresswiki.org/index.php/Pig_iron", "Dwarf Fortress Wiki, Melt, https://dwarffortresswiki.org/index.php/Melt"]
keywords = ["metal industry", "smithing", "metalsmith", "smelting", "forging", "steelmaking", "ore", "anvil"]
+++

## From resources to useful metal

Metalworking is a connected set of activities, not a single building. The
usual route is mining or acquiring ore, smelting it into metal bars, then
forging those bars into finished goods. Bars can also be acquired by trade
or recovered by melting eligible metal objects; recycling does not guarantee
a full refund. Alloy production adds further inputs and smelting steps.
Exactly which ores, metals, reactions, and products are available depends on
the world, civilization, game version, and any mods.

A smelter handles ore and many alloy reactions; a metalsmith's forge uses bars
for items such as weapons, armor, tools, furniture, and crafts. A forge
requires an anvil to build, so an embark anvil or one obtained through trade
can be an important early dependency. Conventional smelters and forges need
refined fuel for heat; magma versions use magma for heat. Charcoal comes from
wood and coke from suitable coal-bearing stone. Raw wood and coal stone are
not interchangeable with finished fuel bars.

Steel is a multi-stage example: iron and flux are used to make pig iron, then
iron, pig iron, and flux are used to make steel. Both reactions also consume
refined fuel as a reagent, even in a magma smelter; a conventional smelter
needs additional fuel for heat. Do not promise steel merely because iron ore
or magma is present. For material categories and loose-stone requirements see
[stone categories](./stone-categories-flux-fuel-iron-magma-safe.md); for heat
versus reaction fuel see [fuel and magma](./fuel-and-magma-workshops.md).

## Priorities and bottlenecks

- Choose goals with the player: essential tools and equipment may take
  priority over trade goods or decoration. Different products accept different
  metals, and recipes can consume different numbers of bars. Check the
  specific job rather than assuming every metal can make every item.
- Compare demand with available ore, bars, flux, refined fuel, and other
  alloy ingredients. Charcoal competes with other uses of wood; flux and ore
  can have competing stone uses. Imported bars or finished goods may be useful
  when a local stage is missing.
- Look for the first stage that is not keeping up: mining, fuel production,
  smelting, alloying, or forging. An empty bar stock might reflect ongoing
  consumption as well as inadequate supply. A forge with no queued jobs does
  not by itself establish a shortage or that metalworking has stopped.
- Check relevant work orders, workshop jobs and their requirements, worker
  labor and availability, stockpile links, and access. `get_reaction` can
  describe supported reactions, but reaction availability is not proof of
  stocked or reachable ingredients; not every ordinary job is a reaction.
  `diagnose_production_block` supplies candidate evidence, not proof that
  counted items satisfy every restriction or are reachable.

For military equipment, material, item type, worker skill, target size, and
uniform needs all matter. Inspect the intended order and actual equipment
rather than equating a bar count with combat readiness; see
[equipment fit](./armor-clothing-sizing-and-production.md). Apply
[production-flow guidance](./production-flow-management.md) to batch sizes
and shared supplies.
