+++
title = "Skills versus labor permissions and job eligibility"
sources = ["Dwarf Fortress Wiki, Labor, https://dwarffortresswiki.org/index.php/Labor", "Dwarf Fortress Wiki, Weaponsmith, https://dwarffortresswiki.org/index.php/Weaponsmith", "DFCompanion unit and work tool help and implementations, lua/dfcompanion/internal/creatures.lua and lua/dfcompanion/internal/work.lua (reviewed 2026-12-04)"]
keywords = ["qualification", "capability", "recruitment"]
+++

## Proficiency is not permission

Keep three questions separate: **how well can this worker do the task, are they
allowed and able to do it, and what other work would reassigning them displace?**

For ordinary labors, dwarves can start unskilled and gain experience by doing
jobs. Skill measures proficiency, not an unlock requirement. It affects speed
and, for quality-producing crafts, output quality. Labor permissions, work
details, specialization, and workshop restrictions are separate checks.
A profession label is not a complete list of permitted work.

For example, no experienced weaponsmith does **not** mean nobody can forge
weapons: a permitted untrained worker can learn weaponsmithing at an appropriate
forge when the job's other requirements are met. Use the task's actual skill;
blacksmith or metalcraft searches are not weaponsmith searches. An experienced
armorsmith is not thereby forbidden from learning a different craft, although
diverting them may sacrifice valuable armor production.

Do not extend this ordinary-labor principle to every occupation or appointment.
Those can have distinct eligibility rules; a promising skill score alone does
not prove a performer or noble can be appointed. Check the relevant role's
rules and current UI, and leave an unexplained exclusion unknown rather than
inventing a prerequisite. Sheriff guidance is in
[the justice article](./justice-system-and-sheriff-appointment.md).

## What an empty candidate search means

`find_candidates` combines **all** supplied filters with AND. Skill names are
substring matches, and a skill or skill-class filter defaults to minimum level
1. These filters inspect recorded skills, not every labor a resident could
learn. **Even `min_skill_level: 0` requires a matching stored skill record**;
it is not a complete search for untrained workers.

An empty result means "no residents matched these filters," not "no one can do
this job." Check terminology and restrictive filters. To consider trainees,
omit both skill and skill-class filters and shortlist residents using relevant
age, health, squad, or attribute filters. Missing skill evidence alone is not
proof of ineligibility.

## Check configuration and competing responsibilities

Use `get_unit_details` with `include: ["skills", "work"]` for a small shortlist,
not full profiles for the entire fortress. `list_work_details` reports policies
and explicit memberships; an Everybody detail need not list every covered
resident as an explicit member. `get_labor_coverage` checks current native labor
toggles using an exact normalized labor name, not a skill caption.

These are configuration observations, not guarantees that a worker will take
the next job. Separately check the workshop, required equipment and materials,
access, and current demands before diagnosing an inability to work.

For "good at X but not essential for Y," compare relevant skills and assignments
against other workers who could cover Y. A worker who is idle right now is not
necessarily dispensable: they may be the only skilled replacement or needed for
an upcoming task. If competing coverage or demand is unknown, recommend a
candidate conditionally rather than asserting that reassignment is harmless.
