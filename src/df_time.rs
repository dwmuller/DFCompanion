//! Game-time values for Dwarf Fortress fortress mode.
//!
//! Fortress time is counted in ticks: 1200 ticks per day, 28 days per month and
//! 12 months per year, for 403,200 ticks per year. Each tick advances the game
//! clock by exactly 72 game-seconds, so a day is 86,400 game-seconds and every
//! game time is a whole number of ticks.
//!
//! [`Timestamp`] stores a year plus a tick offset into that year. Timestamps
//! order chronologically, subtract to a [`SignedDuration`], and render two ways:
//! a padded, sortable string through [`Display`] (also used for serialization)
//! and a player-facing form through [`Timestamp::friendly`]. Parsing also
//! accepts the legacy `YYYY-MM-DD:T` text written by older game data.

use std::fmt::{self, Display, Formatter};
use std::ops::{Add, Neg, Sub};
use std::str::FromStr;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// Ticks in one game day (24 game-hours).
pub const TICKS_PER_DAY: u32 = 1200;
/// Whole game-seconds advanced by one tick.
pub const SECONDS_PER_TICK: u32 = 72;
/// Game-seconds in one day.
pub const SECONDS_PER_DAY: u32 = 86_400;
/// Days in one game month.
pub const DAYS_PER_MONTH: u32 = 28;
/// Months in one game year.
pub const MONTHS_PER_YEAR: u32 = 12;
/// Days in one game year.
pub const DAYS_PER_YEAR: u32 = DAYS_PER_MONTH * MONTHS_PER_YEAR;
/// Ticks in one game year.
pub const TICKS_PER_YEAR: u32 = TICKS_PER_DAY * DAYS_PER_YEAR;
/// Marker between the date and time fields of the sortable format: `F`, for
/// Fortress.
///
/// Deliberately not the ISO 8601 `T`, so a formatted game time cannot be
/// mistaken for a real-world timestamp. Parsing also accepts a space in its
/// place, but the space is never produced.
const DATE_TIME_SEPARATOR: &str = "F";

/// A game time: a year plus a tick offset into that year.
///
/// Derives chronological [`Ord`] because the tick offset is always less than
/// [`TICKS_PER_YEAR`], so `year` is the dominant field.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Timestamp {
    year: u32,
    tick_in_year: u32,
}

impl Timestamp {
    /// Builds a timestamp from a year and a tick offset into that year.
    ///
    /// Returns `None` if `tick_in_year` is not less than [`TICKS_PER_YEAR`].
    pub fn new(year: u32, tick_in_year: u32) -> Option<Self> {
        (tick_in_year < TICKS_PER_YEAR).then_some(Self { year, tick_in_year })
    }

    /// Year of the timestamp.
    pub fn year(&self) -> u32 {
        self.year
    }

    /// Ticks elapsed since the start of the year, in `0..TICKS_PER_YEAR`.
    pub fn tick_in_year(&self) -> u32 {
        self.tick_in_year
    }

    /// Ticks elapsed since the start of the day, in `0..TICKS_PER_DAY`.
    pub fn tick_in_day(&self) -> u32 {
        self.tick_in_year % TICKS_PER_DAY
    }

    /// One-based day of the year, in `1..=336`.
    pub fn day_of_year(&self) -> u32 {
        self.tick_in_year / TICKS_PER_DAY + 1
    }

    /// One-based month of the year, in `1..=12`.
    pub fn month(&self) -> u32 {
        (self.day_of_year() - 1) / DAYS_PER_MONTH + 1
    }

    /// One-based day of the month, in `1..=28`.
    pub fn day(&self) -> u32 {
        (self.day_of_year() - 1) % DAYS_PER_MONTH + 1
    }

    /// Zero-based season of the year (0 = spring through 3 = winter).
    pub fn season(&self) -> u32 {
        (self.month() - 1) / 3
    }

    /// Zero-based hour of the day, in `0..=23`.
    pub fn hour(&self) -> u32 {
        self.seconds_in_day() / 3_600
    }

    /// Zero-based minute of the hour, in `0..=59`.
    pub fn minute(&self) -> u32 {
        self.seconds_in_day() % 3_600 / 60
    }

    /// Zero-based second of the minute, in `0..=59`.
    pub fn second(&self) -> u32 {
        self.seconds_in_day() % 60
    }

    /// Dwarven month name for a one-based month number, or `"Unknown"`.
    pub const fn month_name(month: u32) -> &'static str {
        match month {
            1 => "Granite",
            2 => "Slate",
            3 => "Felsite",
            4 => "Hematite",
            5 => "Malachite",
            6 => "Galena",
            7 => "Limestone",
            8 => "Sandstone",
            9 => "Timber",
            10 => "Moonstone",
            11 => "Opal",
            12 => "Obsidian",
            _ => "Unknown",
        }
    }

    /// Season name for a zero-based season number, or `"Unknown"`.
    pub const fn season_name(season: u32) -> &'static str {
        match season {
            0 => "Spring",
            1 => "Summer",
            2 => "Autumn",
            3 => "Winter",
            _ => "Unknown",
        }
    }

    /// Season-phase name such as `"Early Spring"` for a one-based month number.
    pub const fn season_phase_name(month: u32) -> &'static str {
        match month {
            1 => "Early Spring",
            2 => "Mid Spring",
            3 => "Late Spring",
            4 => "Early Summer",
            5 => "Mid Summer",
            6 => "Late Summer",
            7 => "Early Autumn",
            8 => "Mid Autumn",
            9 => "Late Autumn",
            10 => "Early Winter",
            11 => "Mid Winter",
            12 => "Late Winter",
            _ => "Unknown",
        }
    }

    /// Renders the timestamp for people, for use with `format!`.
    ///
    /// The result is unpadded and names the game month and season phase, for
    /// example `5th Granite, Early Spring, Year 250 14:00:00`. The clock is
    /// always padded `HH:MM:SS`.
    pub fn friendly(&self) -> Friendly<'_> {
        Friendly::new(self, FriendlyDetail::DateAndTime)
    }

    /// Renders the date alone, without the clock reading, for use with
    /// `format!`.
    ///
    /// For example `5th Granite, Early Spring, Year 250`. Prefer it when the
    /// time of day would be noise: the game interface shows no time of day at
    /// all, and almost every fact worth telling the player is recorded to the
    /// day.
    pub fn friendly_date(&self) -> Friendly<'_> {
        Friendly::new(self, FriendlyDetail::Date)
    }

    fn seconds_in_day(&self) -> u32 {
        self.tick_in_day() * SECONDS_PER_TICK
    }

    /// Ticks since the start of year 0, matching the game's own reckoning
    /// (`cur_year * 403200 + cur_year_tick`). Fits in `i64` for every valid
    /// timestamp.
    pub fn absolute_ticks(self) -> i64 {
        self.year as i64 * i64::from(TICKS_PER_YEAR) + self.tick_in_year as i64
    }
}

/// Padded, sortable form, for example `00250-01-05F14:00:00`.
///
/// Padding keeps plain string comparison in the same order as the timestamps.
impl Display for Timestamp {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{:05}-{:02}-{:02}{DATE_TIME_SEPARATOR}{:02}:{:02}:{:02}",
            self.year(),
            self.month(),
            self.day(),
            self.hour(),
            self.minute(),
            self.second()
        )
    }
}

/// How much of a [`Timestamp`] a [`Friendly`] rendering spells out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FriendlyDetail {
    /// Date and clock reading.
    DateAndTime,
    /// Date alone.
    Date,
}

/// Human-readable rendering of a [`Timestamp`], created by
/// [`Timestamp::friendly`] or [`Timestamp::friendly_date`].
///
/// Implements [`Display`] so it can be used directly in `format!`. For example
/// `5th Granite, Early Spring, Year 250 14:00:00`.
pub struct Friendly<'a> {
    timestamp: &'a Timestamp,
    detail: FriendlyDetail,
}

impl<'a> Friendly<'a> {
    const fn new(timestamp: &'a Timestamp, detail: FriendlyDetail) -> Self {
        Self { timestamp, detail }
    }
}

impl Display for Friendly<'_> {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        let timestamp = self.timestamp;
        let day = timestamp.day();
        write!(
            f,
            "{}{} {}, {}, Year {}",
            day,
            ordinal_suffix(day),
            Timestamp::month_name(timestamp.month()),
            Timestamp::season_phase_name(timestamp.month()),
            timestamp.year()
        )?;
        if self.detail == FriendlyDetail::DateAndTime {
            write!(
                f,
                " {:02}:{:02}:{:02}",
                timestamp.hour(),
                timestamp.minute(),
                timestamp.second()
            )?;
        }
        Ok(())
    }
}

/// English ordinal suffix (`"st"`, `"nd"`, `"rd"`, `"th"`) for a day number.
fn ordinal_suffix(day: u32) -> &'static str {
    match (day % 10, day % 100) {
        (_, 11..=13) => "th",
        (1, _) => "st",
        (2, _) => "nd",
        (3, _) => "rd",
        _ => "th",
    }
}

impl FromStr for Timestamp {
    type Err = ParseTimestampError;

    /// Parses `YYYY-MM-DD`, `YYYY-MM-DDFH:MM` or `YYYY-MM-DDFH:MM:SS`.
    ///
    /// Leading zeros are accepted, a space may stand in for the `F` marker, and
    /// surrounding whitespace is ignored. The time must be a whole number of
    /// ticks (each tick is 72 game-seconds).
    ///
    /// The legacy `YYYY-MM-DD:T` form, where `T` is the tick offset into the day
    /// in `0..1200`, is accepted too. Both forms name the same instant, so text
    /// saved in either one parses to the same [`Timestamp`].
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let s = s.trim();
        // A date holds only digits and dashes, so it never contains the marker
        // or a space, and only the legacy form uses a colon that is not part of
        // a clock time. These probes therefore tell the forms apart.
        match s
            .split_once(DATE_TIME_SEPARATOR)
            .or_else(|| s.split_once(' '))
        {
            Some((date, time)) => Self::from_date_and_time(date, Some(time.trim())),
            None => match s.split_once(':') {
                Some((date, tick_in_day)) => Self::from_date_and_tick(date, tick_in_day),
                None => Self::from_date_and_time(s, None),
            },
        }
    }
}

impl Timestamp {
    /// Builds a timestamp from `YYYY-MM-DD` text and an optional `H:MM[:SS]`
    /// clock time, which must be a whole number of ticks.
    fn from_date_and_time(date: &str, time: Option<&str>) -> Result<Self, ParseTimestampError> {
        let (year, month, day) = parse_date_fields(date)?;
        let seconds_in_day = time.map(parse_seconds).transpose()?.unwrap_or(0);
        if seconds_in_day % SECONDS_PER_TICK != 0 {
            return Err(ParseTimestampError::InvalidTime);
        }
        Ok(Self {
            year,
            tick_in_year: ticks_in_year(month, day, seconds_in_day / SECONDS_PER_TICK),
        })
    }

    /// Builds a timestamp from `YYYY-MM-DD` text and a legacy tick offset into
    /// the day, which must be in `0..TICKS_PER_DAY`.
    fn from_date_and_tick(date: &str, tick_in_day: &str) -> Result<Self, ParseTimestampError> {
        let (year, month, day) = parse_date_fields(date)?;
        let tick_in_day: u32 = tick_in_day
            .parse()
            .map_err(|_| ParseTimestampError::InvalidTime)?;
        if tick_in_day >= TICKS_PER_DAY {
            return Err(ParseTimestampError::InvalidTime);
        }
        Ok(Self {
            year,
            tick_in_year: ticks_in_year(month, day, tick_in_day),
        })
    }
}

/// Splits `YYYY-MM-DD` into a year and a validated 1-based month and day.
fn parse_date_fields(date: &str) -> Result<(u32, u32, u32), ParseTimestampError> {
    let mut date_parts = date.split('-');
    let (year, month, day) = match (
        date_parts.next(),
        date_parts.next(),
        date_parts.next(),
        date_parts.next(),
    ) {
        (Some(year), Some(month), Some(day), None) => (year, month, day),
        _ => return Err(ParseTimestampError::InvalidFormat),
    };
    let year: u32 = year.parse().map_err(|_| ParseTimestampError::InvalidYear)?;
    let month: u32 = month
        .parse()
        .map_err(|_| ParseTimestampError::InvalidMonth)?;
    let day: u32 = day.parse().map_err(|_| ParseTimestampError::InvalidDay)?;
    if !(1..=MONTHS_PER_YEAR).contains(&month) {
        return Err(ParseTimestampError::InvalidMonth);
    }
    if !(1..=DAYS_PER_MONTH).contains(&day) {
        return Err(ParseTimestampError::InvalidDay);
    }
    Ok((year, month, day))
}

/// Ticks from the start of the year for a 1-based month and day plus a tick
/// offset into that day.
fn ticks_in_year(month: u32, day: u32, tick_in_day: u32) -> u32 {
    (month - 1) * DAYS_PER_MONTH * TICKS_PER_DAY + (day - 1) * TICKS_PER_DAY + tick_in_day
}

/// Converts an `H:MM[:SS]` clock time to whole game-seconds into the day.
fn parse_seconds(time: &str) -> Result<u32, ParseTimestampError> {
    let mut parts = time.split(':');
    let hour: u32 = parts
        .next()
        .ok_or(ParseTimestampError::InvalidTime)?
        .parse()
        .map_err(|_| ParseTimestampError::InvalidTime)?;
    let minute: u32 = parts
        .next()
        .ok_or(ParseTimestampError::InvalidTime)?
        .parse()
        .map_err(|_| ParseTimestampError::InvalidTime)?;
    let second: u32 = match parts.next() {
        Some(second) => second
            .parse()
            .map_err(|_| ParseTimestampError::InvalidTime)?,
        None => 0,
    };
    if parts.next().is_some() || hour >= 24 || minute >= 60 || second >= 60 {
        return Err(ParseTimestampError::InvalidTime);
    }
    Ok(hour * 3_600 + minute * 60 + second)
}

/// Errors returned when parsing a [`Timestamp`] from text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParseTimestampError {
    /// The text is not shaped like a game date.
    InvalidFormat,
    /// The year is missing or not a number.
    InvalidYear,
    /// The month is missing or not in 1-12.
    InvalidMonth,
    /// The day is missing or not in 1-28.
    InvalidDay,
    /// The time is malformed, out of range, or not a whole number of ticks, or
    /// a legacy tick count is malformed or outside the day.
    InvalidTime,
}

impl Display for ParseTimestampError {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidFormat => {
                f.write_str("expected a game date like \"250-01-05\" or \"250-01-05F14:00:00\"")
            }
            Self::InvalidYear => f.write_str("invalid game year"),
            Self::InvalidMonth => f.write_str("invalid game month, expected 1-12"),
            Self::InvalidDay => f.write_str("invalid game day, expected 1-28"),
            Self::InvalidTime => f.write_str(
                "invalid game time, expected H:MM or H:MM:SS spanning a whole number of 72-second ticks, or a legacy tick count into the day in 0-1199",
            ),
        }
    }
}

impl std::error::Error for ParseTimestampError {}

impl Serialize for Timestamp {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for Timestamp {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = String::deserialize(deserializer)?;
        value.parse().map_err(serde::de::Error::custom)
    }
}

/// A signed span of game time, measured in ticks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct SignedDuration {
    ticks: i64,
}

impl SignedDuration {
    /// A span of `ticks` game ticks.
    pub const fn from_ticks(ticks: i64) -> Self {
        Self { ticks }
    }

    /// The span as a signed number of ticks.
    pub const fn ticks(self) -> i64 {
        self.ticks
    }
}

impl Add for SignedDuration {
    type Output = SignedDuration;

    fn add(self, other: Self) -> Self {
        SignedDuration::from_ticks(self.ticks + other.ticks)
    }
}

impl Sub for SignedDuration {
    type Output = SignedDuration;

    fn sub(self, other: Self) -> Self {
        SignedDuration::from_ticks(self.ticks - other.ticks)
    }
}

impl Neg for SignedDuration {
    type Output = SignedDuration;

    fn neg(self) -> Self {
        SignedDuration::from_ticks(-self.ticks)
    }
}

/// Renders a span as `Nd HH:MM:SS`, negated with a leading `-` when needed.
impl Display for SignedDuration {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        if self.ticks < 0 {
            f.write_str("-")?;
        }
        let ticks = self.ticks.unsigned_abs();
        let days = ticks / u64::from(TICKS_PER_DAY);
        let seconds = ticks % u64::from(TICKS_PER_DAY) * u64::from(SECONDS_PER_TICK);
        write!(
            f,
            "{}d {:02}:{:02}:{:02}",
            days,
            seconds / 3_600,
            seconds % 3_600 / 60,
            seconds % 60
        )
    }
}

impl Sub for Timestamp {
    type Output = SignedDuration;

    fn sub(self, other: Self) -> SignedDuration {
        SignedDuration::from_ticks(self.absolute_ticks() - other.absolute_ticks())
    }
}

impl Add<SignedDuration> for Timestamp {
    type Output = Timestamp;

    /// Shifts the timestamp by `other`, saturating at the start of year 0.
    fn add(self, other: SignedDuration) -> Timestamp {
        let total = self.absolute_ticks() + other.ticks;
        if total < 0 {
            return Timestamp {
                year: 0,
                tick_in_year: 0,
            };
        }
        Timestamp {
            year: (total / i64::from(TICKS_PER_YEAR)) as u32,
            tick_in_year: (total % i64::from(TICKS_PER_YEAR)) as u32,
        }
    }
}

impl Sub<SignedDuration> for Timestamp {
    type Output = Timestamp;

    fn sub(self, other: SignedDuration) -> Timestamp {
        self + -other
    }
}

impl Serialize for SignedDuration {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_i64(self.ticks)
    }
}

impl<'de> Deserialize<'de> for SignedDuration {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Ok(SignedDuration::from_ticks(i64::deserialize(deserializer)?))
    }
}

#[cfg(test)]
mod tests;
