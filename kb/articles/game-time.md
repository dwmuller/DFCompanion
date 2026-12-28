+++
title = "Game time: how fortress dates are reckoned"
sources = ["Dwarf Fortress Wiki, Time, https://dwarffortresswiki.org/index.php/Time (consulted 2026-12-28)"]
keywords = ["date", "calendar", "season", "month", "tick", "time", "timestamp", "year", "granite", "sortable"]
+++

A fortress clock advances in **ticks**: 1200 ticks per day, 28 days per month,
and 12 months per year — 336 days, or 403,200 ticks, to a year. Each tick
moves the clock by 72 game-seconds, so a day is 86,400 game-seconds (24 hours).
Because only whole ticks exist, valid clock readings sit on a 72-second grid:
00:00:00, 00:01:12, 00:02:24, 00:03:36, 00:04:48, 00:06:00, and so on. A
reading's seconds are therefore :00, :12, :24, :36 or :48, and its minute is
never 5, 11, 17, 23, 29, 35, 41, 47, 53 or 59. Times such as 14:05:00 do not
occur in the game, so never report one: quote a time the game produced, or a
whole hour.

The year begins on the 1st of Granite (early spring), and the new year starts
there too. Months have names, in three per season:

| Months | Season phases |
| --- | --- |
| Granite (1), Slate (2), Felsite (3) | Early, Mid and Late Spring |
| Hematite (4), Malachite (5), Galena (6) | Early, Mid and Late Summer |
| Limestone (7), Sandstone (8), Timber (9) | Early, Mid and Late Autumn |
| Moonstone (10), Opal (11), Obsidian (12) | Early, Mid and Late Winter |

## The sortable time format

The companion exchanges game times as one padded, sortable string:

`YYYYY-MM-DDFHH:MM:SS` — for example `00250-01-05F14:00:00`, which is 14:00 on
the 5th of Granite, early spring, year 250.

- A five-digit year, then the two-digit month (01-12) and the two-digit day of
  that month (01-28).
- `F` — for Fortress — separates the date from the 24-hour clock. It is
  deliberately not ISO 8601's `T`, so a game time can never be mistaken for a
  real-world timestamp.
- Every field is zero-padded, so plain string comparison — and therefore any
  lexicographic sort — matches chronological order.
- A bare `YYYYY-MM-DD` means that whole day and parses as its first instant.

This is the form `game_date` fields use, and the form to write in date filters
such as the `from` and `to` bounds of a report query. Older saved data may
still hold the legacy `250-01-05:100` form, where the trailing number counts
ticks into the day (0-1199); it is accepted as input but is never produced.

Call the `format_game_time` tool to turn one of these strings into text for the
player, for example `5th Granite, Early Spring, Year 250 14:00:00`. Never quote
the sortable string itself to the player. Pass `detail` as `date` to leave out
the clock reading and get `5th Granite, Early Spring, Year 250`: the game UI
shows no time of day at all, so the clock is usually not worth naming.

## Telling the player the time

The game's user interface shows almost nothing about the current time of day, so
it is rarely relevant to the user. Name the game month and season phase rather
than a number: "the 5th of Granite, early spring, year 250", or "late spring,
250" when naming a day would be false precision. Relative phrasings ("two days
ago", "next spring") are usually more useful than an absolute date, and the
season is the natural unit for anything on the calendar: migrant waves and
caravans arrive by season, so "early autumn" is the right granularity when
planning around them.

Adventurer mode reckons time differently (172,800 ticks to a day) and is not
modelled.
