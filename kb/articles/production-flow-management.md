+++
title = "Planning work orders and production flow"
sources = ["Brave search AI draft, 2026-12-02", "Dwarf Fortress Wiki, Work orders, https://dwarffortresswiki.org/index.php?title=Work_orders&oldid=325332", "Dwarf Fortress Wiki, Stockpile design, https://dwarffortresswiki.org/index.php?title=Stockpile_design&oldid=318077", "Dwarf Fortress Wiki, Stockpile, https://dwarffortresswiki.org/index.php?title=Stockpile&oldid=325538", "Dwarf Fortress Wiki, Burrow, https://dwarffortresswiki.org/index.php/Burrow", "Dwarf Fortress Wiki, Workshop, https://dwarffortresswiki.org/index.php?title=Workshop&oldid=314663"]
+++

This draft discusses production strategy, not a complete specification of game
mechanics. For validation, order scheduling, and workshop routing, read
`manager-work-order-mechanics`. For input and output link behavior, read
`workshop-stockpile-input-output-links`. When diagnosing a fort, check the
actual orders, workshops, inputs, and restrictions rather than assuming a
particular failure from a symptom alone.

For an overview of related production chains and their shared resources, see
[fortress industries](./fortress-industries-overview.md), with focused guides
to [metalworking](./metalworking-industry.md) and
[textiles](./textile-industry.md).

## Plan batches around demand

Choose a desired reserve and a batch size for each product based on population,
consumption, ingredient availability, and the player's priorities. A small
batch limits overshoot and permits more frequent reconsideration, but may
require more management and leave less buffer. Larger batches reduce ordering
overhead but can consume shared inputs and overshoot a target. There is no
universal reserve or batch size suitable for every fort.

Some approaches to try and adjust as the fort grows:

- **Tight control:** use batches of one to five jobs for costly or rarely
  needed items, trading throughput for less overproduction.
- **Stock band:** trigger below a chosen floor and size the batch toward a
  desired upper reserve. Account for units produced per job and for stock
  consumed while the batch runs; this is not a guaranteed ceiling.
- **Bulk production:** use a larger batch when a predictable seasonal need or
  a plentiful input makes fewer, larger replenishments convenient.

For a repeating order, a low-product condition can trigger replenishment, while
additional input conditions can reduce attempts when materials are scarce. For
example, a meal order might check both the meal count and a suitable cookable
ingredient. Match the condition's item type, material, and units to the job;
recipe requirements and yields vary. To leave a margin for other users of an
input, a player might set its threshold above the batch's estimated needs,
perhaps twice that amount as an experiment; too large a margin can keep an
otherwise viable order idle. Conditions are checked at the order's configured
frequency and should not be relied on as a continuous stop for a running
batch. Other jobs can consume the same ingredients after a check, so
conditions do not reserve supplies or guarantee completion.

## Design a chain, then specialize selectively

Map each stage's ingredients, products, by-products, and competing uses before
setting conditions or links. Allow for containers, fuel, and other required
inputs. For example, plants may be wanted for both brewing and cooking.
Intermediate stock conditions or work-order dependencies can coordinate stages,
but do not guarantee that the next workshop can use the counted items. Avoid
assuming that equal numbers of jobs at adjacent stages produce the right
quantities: recipes, yields, and consumption differ.

Keep related workshops and their supplies near each other when practical to
reduce hauling. A nearby, filtered stockpile can improve locality without
linking it to the workshop, but it does not reserve those materials: an
unlinked workshop can still take eligible inputs elsewhere, and other workshops
can take from the pile. Use input links or workshop-specific orders when
material selection or specialization justifies their restrictions. A workshop
master can limit work to a particular dwarf, at the cost of flexibility.

For distributed plant processing, one possible design is a source pile near
the farms that feeds filtered stockpiles near the relevant workshops. The
destination stockpiles can take from links only without linking them as
workshop inputs. This is a hauling arrangement, not a guarantee of exclusive
use. Consider whether containers help or hinder the particular flow; the
stockpile-design source notes that some older container-cancellation advice may
need verification in current versions.

## Diagnose the whole path

An order condition being satisfied is not proof that its inputs are usable by a
particular worker or workshop. Check, as applicable:

- The order's conditions, check frequency, remaining batch, workshop routing,
  and whether manager validation is required and complete.
- The recipe, available ingredients and containers, item restrictions, and
  competing jobs; stock counts and job-eligible inputs need not match.
- Input links and output destinations, including less obvious ingredients and
  by-products. Links are optional but can introduce restrictions.
- Worker labor, workshop access, and active burrows. An assigned worker's
  active burrows can restrict jobs and material pickup; a burrow can also
  restrict material sourcing for workshops inside it. Check their actual
  settings and assignments, rather than assuming a burrow explains a failure.

Treat these as possible causes to investigate, not automatic diagnoses.
