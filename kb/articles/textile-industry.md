+++
title = "Textile industry: fibers, thread, cloth, and clothing"
sources = ["Dwarf Fortress Wiki, Textile industry, https://dwarffortresswiki.org/index.php/Textile_industry (older migrated content; check current mechanics)", "Dwarf Fortress Wiki, Thread, https://dwarffortresswiki.org/index.php/Thread", "Dwarf Fortress Wiki, Wool, https://dwarffortresswiki.org/index.php/Wool", "Dwarf Fortress Wiki, Loom, https://dwarffortresswiki.org/index.php/Loom", "Dwarf Fortress Wiki, Standing orders, https://dwarffortresswiki.org/index.php/Standing_orders", "Dwarf Fortress Wiki, Clothing, https://dwarffortresswiki.org/index.php/Clothing", "Dwarf Fortress Wiki, Dye, https://dwarffortresswiki.org/index.php/Dye", "Dwarf Fortress Wiki, Thresher, https://dwarffortresswiki.org/index.php/Thresher"]
keywords = ["cloth industry", "tailoring", "weaving", "weaver", "loom", "spinning", "yarn", "shearing", "pig tails", "rope reed"]
+++

## Routes to cloth

The textile chain turns suitable fibers into thread, then cloth, then finished
products. A fortress can use one route, combine routes, or trade for materials
and clothing rather than producing every stage itself.

- **Plant fiber:** grow or acquire a suitable fibrous plant, such as pig tails
  or rope reed, and process it at a farmer's workshop into thread. Not every
  crop yields fiber. The same plants can have other uses, so coordinate with
  farming and brewing needs.
- **Wool:** shear a suitable animal at a farmer's workshop, spin its wool into
  yarn there, and weave it. Animals need time to regrow wool between shearings;
  herd care and pastures can constrain supply. The wool source is stored as
  hair/wool in refuse stockpiles, not as finished cloth.
- **Silk:** weavers collect accessible spider webs at a loom to obtain thread,
  then weave it. Web collection may expose workers to danger; do not assume
  cavern webs are safe or accessible.

Weavable thread becomes cloth at a loom. Not all thread is weavable: for
example, thread spun from the hair of non-shearable animals cannot be made
into cloth, though it can have other uses. Game versions and mods can change
materials and recipes.

## Wool production has a long replenishment interval

The wiki describes **300 in-game days between shearings** for an animal to
regrow its wool. A small herd therefore supplies periodic batches, not a
continuous stream of fiber. An idle shearing order shortly after the animals
were sheared can be expected; it does not by itself establish a missing worker,
bad workshop, or inaccessible pasture.

When advising on a clothing shortage, distinguish wool waiting to regrow from
raw wool waiting to be spun, yarn waiting to be woven, and cloth waiting to be
made into garments. More spinning or weaving capacity cannot shorten wool
regrowth. If the last shearing dates or current readiness are not exposed by
the tools, leave them unknown and ask the player to inspect the animals rather
than claiming they are ready.

Plan a cloth or clothing reserve to bridge the interval. If observed demand
outstrips the herd's supply, consider plant fiber, safely accessible silk,
imports, or a larger herd with adequate food and care. Do not recommend more
animals without checking whether the fort can support them.

## Products and shared demand

A clothier's shop turns cloth into clothing and other goods; textiles also
support bags, ropes, crafts, and other products. Clothes wear out, so an
ongoing supply may matter more than a one-time batch. Balance clothing with
other demand, including bags for production and thread for hospital sutures.
Leather clothing is a separate chain involving hides and tanning, not evidence
that a cloth chain is working. Fit, available wearers, and existing supplies
matter as well as production; see [equipment fit](./armor-clothing-sizing-and-production.md).

Dyeing is optional: dye is applied to thread or cloth before making finished
goods. It adds material, worker, and processing requirements. Standing orders
can automatically collect webs and weave eligible thread, and can restrict
clothiers to dyed cloth. Automatic weaving can compete with other thread needs;
check the fort's actual settings before recommending changes. Available
DFHack automation such as `tailor` can also affect clothing orders.

## Diagnose the chain

Follow the actual bottleneck from source to output: relevant plants or wool,
processing and spinning jobs, weavable thread, loom activity, cloth, and
clothier jobs. Check orders and workshop queues separately, including
automatic jobs; inspect workers, stockpile acceptance and links, and access.
Check the applicable clothing and dye settings in the game when tools cannot
expose them. An observed item count is not proof the right material is
available to a particular job, and absence from a visible-stock search does
not include items carried by creatures or hidden tiles.

Coordinate quantities with the player's desired reserves instead of assuming
that each job at one stage supplies exactly one downstream job. See
[production flow](./production-flow-management.md) and
[farm crop mechanics](./farm-plot-yields-and-crop-mechanics.md) for shared
inputs and planning.
