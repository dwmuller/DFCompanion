use super::*;

fn at(year: u32, tick_in_year: u32) -> Timestamp {
    Timestamp::new(year, tick_in_year).expect("tick in range")
}

#[test]
fn new_rejects_a_tick_outside_the_year() {
    assert!(Timestamp::new(250, TICKS_PER_YEAR).is_none());
    assert!(Timestamp::new(250, TICKS_PER_YEAR - 1).is_some());
}

#[test]
fn calendar_fields_follow_the_game_calendar() {
    let start = at(250, 0);
    assert_eq!(
        (start.year(), start.month(), start.day(), start.season()),
        (250, 1, 1, 0)
    );
    assert_eq!(start.day_of_year(), 1);

    // One day into the year is still the first of Granite.
    assert_eq!(at(250, TICKS_PER_DAY).day_of_year(), 2);
    assert_eq!(
        (at(250, TICKS_PER_DAY).month(), at(250, TICKS_PER_DAY).day()),
        (1, 2)
    );

    // The second month starts after 28 days.
    let slate = at(250, 28 * TICKS_PER_DAY);
    assert_eq!((slate.month(), slate.day(), slate.season()), (2, 1, 0));

    let last = at(250, TICKS_PER_YEAR - 1);
    assert_eq!(
        (last.month(), last.day(), last.season(), last.day_of_year()),
        (12, 28, 3, 336)
    );
}

#[test]
fn clock_is_exact_game_seconds() {
    // One tick is 72 game-seconds.
    let t = at(250, 1);
    assert_eq!((t.hour(), t.minute(), t.second()), (0, 1, 12));

    let t = at(250, TICKS_PER_DAY - 1);
    assert_eq!((t.hour(), t.minute(), t.second()), (23, 58, 48));
}

#[test]
fn display_is_padded_and_sortable() {
    assert_eq!(at(250, 0).to_string(), "00250-01-01F00:00:00");
    assert_eq!(
        at(250, TICKS_PER_YEAR - 1).to_string(),
        "00250-12-28F23:58:48"
    );
    // Padding keeps string order equal to chronological order.
    assert!(at(250, 0).to_string() < at(250, TICKS_PER_YEAR - 1).to_string());
}

#[test]
fn friendly_names_the_month_and_season_phase() {
    assert_eq!(
        at(250, 0).friendly().to_string(),
        "1st Granite, Early Spring, Year 250 00:00:00"
    );
    assert_eq!(
        at(250, TICKS_PER_YEAR - 1).friendly().to_string(),
        "28th Obsidian, Late Winter, Year 250 23:58:48"
    );
    // "Mid" phases and the 11th-13th ordinal exception.
    assert_eq!(
        at(250, 28 * TICKS_PER_DAY).friendly().to_string(),
        "1st Slate, Mid Spring, Year 250 00:00:00"
    );
    assert_eq!(ordinal_suffix(11), "th");
    assert_eq!(ordinal_suffix(13), "th");
    assert_eq!(ordinal_suffix(22), "nd");
    assert_eq!(ordinal_suffix(23), "rd");
}

#[test]
fn friendly_date_omits_the_clock() {
    assert_eq!(
        at(250, 0).friendly_date().to_string(),
        "1st Granite, Early Spring, Year 250"
    );
    assert_eq!(
        at(250, TICKS_PER_YEAR - 1).friendly_date().to_string(),
        "28th Obsidian, Late Winter, Year 250"
    );
    // The date form is the friendly form minus its trailing clock, so the two
    // cannot drift apart when months or season names change.
    let timestamp = at(250, 0);
    assert_eq!(
        timestamp.friendly().to_string(),
        format!("{} 00:00:00", timestamp.friendly_date())
    );
}

#[test]
fn documented_examples_are_real_timestamps() {
    // These strings are quoted in `friendly`'s and `friendly_date`'s doc
    // comments, the game-time KB article, and the format_game_time tool
    // description. Nothing else checks that they describe times the game can
    // actually produce, so pin them.
    let timestamp = "00250-01-05F14:00:00".parse::<Timestamp>().unwrap();
    assert_eq!(
        timestamp.friendly().to_string(),
        "5th Granite, Early Spring, Year 250 14:00:00"
    );
    assert_eq!(
        timestamp.friendly_date().to_string(),
        "5th Granite, Early Spring, Year 250"
    );
    // Clock readings sit on a 72-second grid, so only some exist: the seconds
    // must be a multiple of 12 and the minute is never 5 modulo 6.
    for impossible in [
        "00250-01-05F14:05:00",
        "00250-01-05F00:05:00",
        "00250-01-05F00:00:01",
    ] {
        assert!(impossible.parse::<Timestamp>().is_err(), "{impossible}");
    }
}

#[test]
fn season_names_cover_every_season() {
    assert_eq!(
        (0..4).map(Timestamp::season_name).collect::<Vec<_>>(),
        ["Spring", "Summer", "Autumn", "Winter"]
    );
}

#[test]
fn parses_padded_and_unpadded_dates() {
    assert_eq!(
        "00250-01-01F00:00:00".parse::<Timestamp>().unwrap(),
        at(250, 0)
    );
    assert_eq!("250-01-01".parse::<Timestamp>().unwrap(), at(250, 0));
    // `00:01:12` is one tick into the day.
    assert_eq!(
        "250-01-01F00:01:12".parse::<Timestamp>().unwrap(),
        at(250, 1)
    );
    assert_eq!(
        "250-12-28F23:58:48".parse::<Timestamp>().unwrap(),
        at(250, TICKS_PER_YEAR - 1)
    );
}

#[test]
fn parse_round_trips_display() {
    for tick in [
        0,
        1,
        TICKS_PER_DAY - 1,
        TICKS_PER_DAY,
        28 * TICKS_PER_DAY,
        TICKS_PER_YEAR - 1,
    ] {
        let timestamp = at(250, tick);
        assert_eq!(
            timestamp.to_string().parse::<Timestamp>().unwrap(),
            timestamp
        );
    }
}

#[test]
fn rejects_invalid_dates_and_times() {
    assert_eq!(
        "250-13-01".parse::<Timestamp>(),
        Err(ParseTimestampError::InvalidMonth)
    );
    assert_eq!(
        "250-01-29".parse::<Timestamp>(),
        Err(ParseTimestampError::InvalidDay)
    );
    assert_eq!(
        "x-01-01".parse::<Timestamp>(),
        Err(ParseTimestampError::InvalidYear)
    );
    assert_eq!(
        "250-01".parse::<Timestamp>(),
        Err(ParseTimestampError::InvalidFormat)
    );
    assert_eq!(
        "250-01-01F24:00".parse::<Timestamp>(),
        Err(ParseTimestampError::InvalidTime)
    );
    // 00:00:01 is not a whole number of game ticks (each tick is 72 seconds).
    assert_eq!(
        "250-01-01F00:00:01".parse::<Timestamp>(),
        Err(ParseTimestampError::InvalidTime)
    );
    // ISO-8601-style `T` is rejected, so a formatted game time can never be
    // mistaken for a real-world one. A space is accepted instead; see
    // `accepts_a_space_in_place_of_the_separator`.
    assert!("250-01-01T00:00:00".parse::<Timestamp>().is_err());
}

#[test]
fn accepts_a_space_in_place_of_the_separator() {
    // Hand-typed text may use a space where the module writes `F`. The space
    // is accepted on input only and is never produced.
    assert_eq!(
        "250-01-01 00:00:00".parse::<Timestamp>().unwrap(),
        at(250, 0)
    );
    assert_eq!(
        "00250-01-05 14:00:00".parse::<Timestamp>().unwrap(),
        "00250-01-05F14:00:00".parse::<Timestamp>().unwrap()
    );
    // Surrounding whitespace is ignored as well.
    assert_eq!(
        "  250-01-01 02:00:00  ".parse::<Timestamp>().unwrap(),
        at(250, 100)
    );
    assert_eq!(at(250, 100).to_string(), "00250-01-01F02:00:00");
}

#[test]
fn parses_legacy_tick_dates() {
    // The legacy form names the same instants as the current one: `:100` is
    // 100 ticks into the day, or 02:00:00.
    assert_eq!(
        "250-01-02:100".parse::<Timestamp>().unwrap(),
        at(250, TICKS_PER_DAY + 100)
    );
    assert_eq!(
        "250-01-02:100".parse::<Timestamp>().unwrap(),
        "250-01-02F02:00:00".parse::<Timestamp>().unwrap()
    );
    assert_eq!("250-01-01:0".parse::<Timestamp>().unwrap(), at(250, 0));
    // `%03d` pads the year to three digits but longer years still print whole.
    assert_eq!(
        "250-12-28:1199".parse::<Timestamp>().unwrap(),
        at(251, 0) - SignedDuration::from_ticks(1)
    );
}

#[test]
fn rejects_invalid_legacy_tick_dates() {
    assert_eq!(
        "250-01-01:1200".parse::<Timestamp>(),
        Err(ParseTimestampError::InvalidTime)
    );
    assert_eq!(
        "250-01-01:abc".parse::<Timestamp>(),
        Err(ParseTimestampError::InvalidTime)
    );
    assert_eq!(
        "250-01-01:1:2".parse::<Timestamp>(),
        Err(ParseTimestampError::InvalidTime)
    );
    // Date validation still applies to the legacy form.
    assert_eq!(
        "250-13-01:0".parse::<Timestamp>(),
        Err(ParseTimestampError::InvalidMonth)
    );
}

#[test]
fn ordering_spans_years() {
    assert!(at(250, TICKS_PER_YEAR - 1) < at(251, 0));
    assert!(at(250, 0) < at(250, 1));
}

#[test]
fn subtract_and_add_durations() {
    let start = at(250, 0);
    let later = at(250, TICKS_PER_DAY);
    let diff = later - start;
    assert_eq!(diff.ticks(), i64::from(TICKS_PER_DAY));
    assert_eq!(start + diff, later);
    assert_eq!(later - diff, start);

    // Durations cross year boundaries in both directions.
    assert_eq!(at(251, 0) - diff, at(250, TICKS_PER_YEAR - TICKS_PER_DAY));
    assert_eq!(
        at(251, 0) - SignedDuration::from_ticks(i64::from(TICKS_PER_YEAR)),
        start
    );

    // Shifting before the start of year 0 saturates there.
    let epoch = at(0, 0);
    assert_eq!(epoch - diff, epoch);
    assert_eq!(epoch + SignedDuration::from_ticks(-5), epoch);
}

#[test]
fn durations_add_subtract_and_negate() {
    let day = SignedDuration::from_ticks(i64::from(TICKS_PER_DAY));
    let hour = SignedDuration::from_ticks(50);
    assert_eq!((day + hour).ticks(), i64::from(TICKS_PER_DAY) + 50);
    assert_eq!((day - hour).ticks(), i64::from(TICKS_PER_DAY) - 50);
    assert_eq!((-day).ticks(), -i64::from(TICKS_PER_DAY));
    assert_eq!(SignedDuration::default(), SignedDuration::from_ticks(0));
}

#[test]
fn duration_display_shows_days_and_clock() {
    assert_eq!(SignedDuration::from_ticks(0).to_string(), "0d 00:00:00");
    assert_eq!(
        SignedDuration::from_ticks(i64::from(TICKS_PER_DAY)).to_string(),
        "1d 00:00:00"
    );
    assert_eq!(
        SignedDuration::from_ticks(i64::from(TICKS_PER_DAY) + 1).to_string(),
        "1d 00:01:12"
    );
    assert_eq!(
        SignedDuration::from_ticks(-i64::from(TICKS_PER_DAY)).to_string(),
        "-1d 00:00:00"
    );
}

#[test]
fn timestamps_serialize_as_padded_strings() {
    let timestamp = at(250, 0);
    let json = serde_json::to_string(&timestamp).unwrap();
    assert_eq!(json, "\"00250-01-01F00:00:00\"");
    assert_eq!(serde_json::from_str::<Timestamp>(&json).unwrap(), timestamp);
}

#[test]
fn deserializes_legacy_strings_from_saved_state() {
    // Serialization goes through `Display`, but deserialization goes through
    // `FromStr`, so dates saved by older versions still load.
    assert_eq!(
        serde_json::from_str::<Timestamp>("\"250-01-02:100\"").unwrap(),
        at(250, TICKS_PER_DAY + 100)
    );
}

#[test]
fn durations_serialize_as_tick_counts() {
    let duration = SignedDuration::from_ticks(-2_400);
    let json = serde_json::to_string(&duration).unwrap();
    assert_eq!(json, "-2400");
    assert_eq!(
        serde_json::from_str::<SignedDuration>(&json).unwrap(),
        duration
    );
}
