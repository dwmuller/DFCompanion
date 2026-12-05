+++
title = "Manager work order validation, scheduling, and DFHack tools"
sources = ["DFHack stable documentation, DFHack 53.17-r1 — DFHack 53.17-r1 documentation, https://docs.dfhack.org/en/stable/docs/changelogs/news.html (consulted 2026-12-03)", "DFHack stable documentation, DFHack tool tags — DFHack 53.17-r1 documentation, https://docs.dfhack.org/en/stable/docs/Tags.html (consulted 2026-12-03)", "DFHack stable documentation, DFHack tools — DFHack 53.17-r1 documentation, https://docs.dfhack.org/en/stable/docs/Tools.html (consulted 2026-12-03)", "DFHack stable documentation, Quickstart guide — DFHack 53.17-r1 documentation, https://docs.dfhack.org/en/stable/docs/Quickstart.html (consulted 2026-12-03)", "DFHack stable documentation, buildingplan — DFHack 53.17-r1 documentation, https://docs.dfhack.org/en/stable/docs/tools/buildingplan.html (consulted 2026-12-03)", "DFHack stable documentation, do-job-now — DFHack 53.17-r1 documentation, https://docs.dfhack.org/en/stable/docs/tools/do-job-now.html (consulted 2026-12-03)", "DFHack stable documentation, gui/companion-order — DFHack 53.17-r1 documentation, https://docs.dfhack.org/en/stable/docs/tools/gui/companion-order.html (consulted 2026-12-03)", "DFHack stable documentation, gui/settings-manager — DFHack 53.17-r1 documentation, https://docs.dfhack.org/en/stable/docs/tools/gui/settings-manager.html (consulted 2026-12-03)", "DFHack stable documentation, gui/workorder-details — DFHack 53.17-r1 documentation, https://docs.dfhack.org/en/stable/docs/tools/gui/workorder-details.html (consulted 2026-12-03)", "DFHack stable documentation, gui/workshop-job — DFHack 53.17-r1 documentation, https://docs.dfhack.org/en/stable/docs/tools/gui/workshop-job.html (consulted 2026-12-03)", "DFHack stable documentation, jobutils — DFHack 53.17-r1 documentation, https://docs.dfhack.org/en/stable/docs/tools/jobutils.html (consulted 2026-12-03)", "DFHack stable documentation, orders — DFHack 53.17-r1 documentation, https://docs.dfhack.org/en/stable/docs/tools/orders.html (consulted 2026-12-03)", "DFHack stable documentation, prioritize — DFHack 53.17-r1 documentation, https://docs.dfhack.org/en/stable/docs/tools/prioritize.html (consulted 2026-12-03)", "DFHack stable documentation, sort — DFHack 53.17-r1 documentation, https://docs.dfhack.org/en/stable/docs/tools/sort.html (consulted 2026-12-03)", "DFHack stable documentation, stockflow — DFHack 53.17-r1 documentation, https://docs.dfhack.org/en/stable/docs/tools/stockflow.html (consulted 2026-12-03)", "DFHack stable documentation, work-now — DFHack 53.17-r1 documentation, https://docs.dfhack.org/en/stable/docs/tools/work-now.html (consulted 2026-12-03)", "DFHack stable documentation, workflow — DFHack 53.17-r1 documentation, https://docs.dfhack.org/en/stable/docs/tools/workflow.html (consulted 2026-12-03)", "DFHack stable documentation, workorder — DFHack 53.17-r1 documentation, https://docs.dfhack.org/en/stable/docs/tools/workorder.html (consulted 2026-12-03)", "Dwarf Fortress Wiki, Manager, https://dwarffortresswiki.org/index.php?title=Manager&oldid=312291", "Dwarf Fortress Wiki, Noble, https://dwarffortresswiki.org/index.php?title=Noble&oldid=320809", "Dwarf Fortress Wiki, Office, https://dwarffortresswiki.org/index.php?title=Office&oldid=314166", "Dwarf Fortress Wiki, Organizer, https://dwarffortresswiki.org/index.php?title=Organizer&oldid=304439", "Dwarf Fortress Wiki, Standing orders, https://dwarffortresswiki.org/index.php?title=Standing+orders&oldid=317898", "Dwarf Fortress Wiki, Work orders, https://dwarffortresswiki.org/index.php?title=Work+orders&oldid=325332", "Dwarf Fortress Wiki, Workshop, https://dwarffortresswiki.org/index.php?title=Workshop&oldid=314663"]
keywords = []
+++

An idle manager work order does not necessarily mean missing materials or a
broken workshop: at 20 or more citizens, work orders cannot generate workshop
jobs until the manager validates them. Validation happens at the manager's
assigned office (an office zone assigned to the manager with at least a chair or
throne), at a speed governed by the Organizer skill. Before diagnosing
production failure, check whether a manager is appointed, has a valid office,
and is free rather than busy with distant tasks, military duty, or personal
needs. Players can't directly enable or disable work orders, except by manipulating
work order conditions.

Orders also wait on conditions, frequency, and workshop routing. Multiple
conditions use logical AND, and condition checks run only at the order's
configured frequency (daily, monthly, seasonally, or yearly), leaving orders
idle between checks. Repeating orders listed ahead of one-time orders can
prevent one-time orders from ever completing. General orders dispatch to any
matching workshop with "General work orders allowed" above 0 (default 5), while
workshop-specific orders run only at that workshop. (In v50+, setting a material
restriction after manager validation may be ignored until the order is
recreated.)

For supported simple item conditions, `list_work_orders` compares a current
visible-stock count with the specified threshold and identifies likely input
or output matches where possible. This observation is not the game's own
manager count, and an unevaluated condition has no inferred result. Counts may
differ because of ownership, containers, reservations, or other game rules.
The stored `is_active` flag and an observed comparison do not predict when an
order will activate, especially while paused. For example, zero steel bars is
less than 50; that output condition alone does not explain an idle order.

Relevant DFHack tools (documented for 53.17-r1; version and enabled tools vary,
check get_dfhack_automation for active helpers):
- `orders sort` puts one-time orders before yearly, seasonal, monthly, and daily
  repeating orders; `orders recheck` resets Active orders back to Checking to
  reevaluate stale conditions; `orders` also adds order libraries and workshop
  skill/labor restriction overlays.
- `prioritize -a defaults` boosts noble tasks including work-order management.
- `workorder` and `stockflow` enqueue manager orders via CLI/JSON or stockpile
  space (still requiring validation), whereas `workflow` manages workshop repeat
  jobs directly.
