+++
title = "Justice system mechanics and sheriff appointment requirements"
sources = ["DFHack stable documentation, justice — DFHack 53.17-r1 documentation, https://docs.dfhack.org/en/stable/docs/tools/justice.html (consulted 2026-12-04)", "Dwarf Fortress Wiki, Captain of the guard, https://dwarffortresswiki.org/index.php?title=Captain+of+the+guard&oldid=312132", "Dwarf Fortress Wiki, Demand, https://dwarffortresswiki.org/index.php?title=Demand&oldid=316200", "Dwarf Fortress Wiki, Dungeon (zone), https://dwarffortresswiki.org/index.php?title=Dungeon+%28zone%29&oldid=321232", "Dwarf Fortress Wiki, Fortress guard, https://dwarffortresswiki.org/index.php?title=Fortress+guard&oldid=309945", "Dwarf Fortress Wiki, Hammerer, https://dwarffortresswiki.org/index.php?title=Hammerer&oldid=312142", "Dwarf Fortress Wiki, Intrigue, https://dwarffortresswiki.org/index.php?title=Intrigue&oldid=324529", "Dwarf Fortress Wiki, Justice, https://dwarffortresswiki.org/index.php?title=Justice&oldid=325598", "Dwarf Fortress Wiki, Mandate, https://dwarffortresswiki.org/index.php?title=Mandate&oldid=322379", "Dwarf Fortress Wiki, Mayor, https://dwarffortresswiki.org/index.php?title=Mayor&oldid=315414", "Dwarf Fortress Wiki, Noble, https://dwarffortresswiki.org/index.php?title=Noble&oldid=320809", "Dwarf Fortress Wiki, Office, https://dwarffortresswiki.org/index.php?title=Office&oldid=314166", "Dwarf Fortress Wiki, Position token, https://dwarffortresswiki.org/index.php?title=Position+token&oldid=315713", "Dwarf Fortress Wiki, Restraint, https://dwarffortresswiki.org/index.php?title=Restraint&oldid=324910", "Dwarf Fortress Wiki, Sheriff, https://dwarffortresswiki.org/index.php?title=Sheriff&oldid=308542", "Dwarf Fortress Wiki, Zone, https://dwarffortresswiki.org/index.php?title=Zone&oldid=320095"]
keywords = []
+++

Dwarven justice requires an appointed **sheriff** (early game) or **captain of
the guard** (50+ citizens) to enforce sentences; without one, crimes accumulate
with no statute of limitations and trigger a backlog of punishments once
appointed. Appointing a sheriff has no population, skill, or room
prerequisites—it only requires an **expedition leader** or **mayor** on the
Nobles screen. Once appointed, the sheriff expects **Modest** rooms (value >=
100 each for bedroom, dining room, and office; overlapping zones have 0 value)
plus 1 chest, 1 cabinet, 1 weapon rack, and 1 armor stand. Once the fortress
reaches 50 citizens and elects a mayor, the sheriff position disappears and is
replaced by the **captain of the guard**, who expects standard rooms (value >=
250) and leads the **fortress guard** squad.

Crimes include mandate/export-ban violations, tantrum violence or vandalism,
artifact theft, murder, vampire feeding, and espionage. Mandate infractions
convict automatically, whereas murders and plots require player conviction or
**interrogation** (in the officer's office using social skills; interrogating
innocents has no penalty beyond lost work time). Weak, untrained dwarves make
safer enforcers because strong ones often maim or kill convicts during beatings.

Punishments escalate from beatings to **dungeon** imprisonment to **50
hammerstrikes** by an appointed **hammerer** (capital crimes like murder). If no
dungeon zone has a free **restraint** (chain/rope) or **cage**—or no chain
specifically for a hammering—the sentence downgrades to a beating. **Chains**
are preferable to cages because chained prisoners can use adjacent beds, tables,
chairs, and food/booze stockpiles, whereas caged prisoners rely on haulers for
food and water. Children, babies, insane or strange-mood dwarves, and animals
are exempt. (In DFHack 53.17-r1, `justice` lists convicts and `justice pardon`
commutes prison sentences, not beatings or hammerings.)
