+++
title = "Workshop and stockpile input/output flow and linking rules"
sources = ["Dwarf Fortress Wiki, Clutter, https://dwarffortresswiki.org/index.php?title=Clutter&oldid=313528", "Dwarf Fortress Wiki, Stockpile design, https://dwarffortresswiki.org/index.php?title=Stockpile+design&oldid=318077", "Dwarf Fortress Wiki, Stockpile, https://dwarffortresswiki.org/index.php?title=Stockpile&oldid=325538", "Dwarf Fortress Wiki, Workshop, https://dwarffortresswiki.org/index.php?title=Workshop&oldid=314663"]
keywords = []
+++

Workshops do not need linked input stockpiles to receive materials: an unlinked
workshop pulls required inputs from anywhere accessible on the map, choosing the
suitable item nearest to the worker's current location (whether in a stockpile,
another workshop, or loose on the ground). Setting a stockpile to give to a
workshop is restrictive, not merely a priority hint—once any stockpile gives to
a workshop, that workshop will take inputs only from its linked stockpiles.
Production commonly stalls when an input link supplies one reagent (such as ore
or plants) while omitting another required item such as fuel, flux, empty
barrels or bags, or items marked for melting.

Output hauling follows the same pattern. With no output links, haulers move
finished goods to any matching stockpile that accepts from anywhere. If no
stockpile accepts them, items remain in the workshop, allowing nearby downstream
workshops to pull intermediate goods directly, though heavy accumulation
eventually causes clutter slowdowns (doubling task time at the first clutter
threshold and scaling up to 10x). If a stockpile is linked to take from a
workshop, any output not accepted by a linked stockpile stays in the workshop
and will not be hauled to other unlinked stockpiles.

Stockpiles accept matching items from anywhere by default; enabling "take from
links only" restricts a stockpile to items from explicitly linked workshops or
stockpiles. A stockpile can give to another, but the same two stockpiles cannot
feed each other in both directions. Items currently tasked for hauling—or
inside a container tasked for hauling—can be unavailable until the haul
finishes. The stockpile-design source notes that some container-related
cancellation behavior may have changed in newer versions, so check the
specific situation before treating this as the cause.
