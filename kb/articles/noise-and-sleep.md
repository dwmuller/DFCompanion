+++
title = "Noise sources and sleep disruption"
sources = ["Dwarf Fortress Wiki, Bedroom design, https://dwarffortresswiki.org/index.php?title=Bedroom+design&oldid=317930", "Dwarf Fortress Wiki, Engraving, https://dwarffortresswiki.org/index.php?title=Engraving&oldid=325406", "Dwarf Fortress Wiki, Noise, https://dwarffortresswiki.org/index.php?title=Noise&oldid=320003", "Dwarf Fortress Wiki, Sleep, https://dwarffortresswiki.org/index.php?title=Sleep&oldid=308922", "Dwarf Fortress Wiki, Smoothing, https://dwarffortresswiki.org/index.php?title=Smoothing&oldid=319025", "Dwarf Fortress Wiki, Thought, https://dwarffortresswiki.org/index.php?title=Thought&oldid=321553"]
keywords = []
+++

Noise in Fortress mode is generated only when five specific jobs
complete—digging (radius 8 tiles), wood cutting (8), removing constructions (8),
engraving (4), and carving fortifications (4)—or by howling spirit ghosts, not
by workshops or passing dwarves. Walls and doors provide no insulation. Noise
radiates as a 3D cube in all directions (x, y, and z-levels) from the source
tile: a radius-4 job affects a 9×9 area across 9 z-levels (±4 z), and a radius-8
job affects a 17×17 area across 17 z-levels (±8 z).

Depending on loudness and proximity, a dwarf sleeping inside that cube can sleep
uneasily, be disturbed by loud noises, or be woken up entirely, producing
increasingly negative thoughts. Those thoughts appear in the dwarf's recent
thoughts (visible via `get_unit_details` with `include=["mind"]`) only after the
dwarf wakes up. Noise in cavern layers can also agitate forgotten beasts, though
fortress wealth has a much larger impact; whether howling spirits affect beast
agitation is uncertain.

When diagnosing noise complaints in bedrooms, dormitories, hospitals, jails, or
sleeping barracks, check for mining, engraving, construction removal, or surface
wood cutting within ±8 tiles horizontally and vertically—or unburied dead
causing ghosts—rather than nearby workshops or foot traffic. Placing sleeping
quarters more than 8 z-levels below surface trees avoids wood-cutting noise, and
completing digging and engraving before assigning beds prevents
construction-phase disruption.
