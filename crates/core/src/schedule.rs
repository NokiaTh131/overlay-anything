//! Pure schedule engine behind `Pack::where_is()`. No SQLite here, so every
//! rule of the lookup can be unit-tested on synthetic data.
//!
//! Algorithm:
//! 1. Build a [`Context`] (weekday from day of month, festivals active today).
//! 2. Keep the rules whose present conditions all hold ([`rule_matches`]).
//! 3. Pick the matching rule with the lowest `priority` (ties: first in input order).
//! 4. Within that rule, follow the last entry with `time <= query time`;
//!    the next entry's time is `until`. Before the first entry the NPC is at home.

use crate::model::{Conditions, ScheduleEntry, ScheduleRule, Season, Weather, Weekday};

/// Everything a rule's conditions can look at.
#[derive(Debug, Clone, PartialEq)]
pub struct Context<'a> {
    pub season: Season,
    pub day: u8,
    pub weekday: Weekday,
    pub weather: Weather,
    /// Player's hearts with the schedule's own NPC.
    pub hearts: u8,
    pub year: u32,
    /// Festival ids taking place today.
    pub festivals_today: &'a [String],
}

impl<'a> Context<'a> {
    /// `hearts` defaults to 0 and `year` to 1 when `None`.
    pub fn new(
        season: Season,
        day: u8,
        weather: Weather,
        hearts: Option<u8>,
        year: Option<u32>,
        festivals_today: &'a [String],
    ) -> Self {
        Context {
            season,
            day,
            weekday: Weekday::from_day_of_month(day),
            weather,
            hearts: hearts.unwrap_or(0),
            year: year.unwrap_or(1).max(1),
            festivals_today,
        }
    }
}

/// True when every present condition holds. Lists are OR within themselves.
///
/// `npc` is the schedule's own NPC id: a heart condition naming another NPC
/// can't be checked from the query (which only carries hearts for this NPC),
/// so it is treated as 0 hearts.
pub fn rule_matches(c: &Conditions, npc: &str, ctx: &Context<'_>) -> bool {
    if let Some(s) = &c.season {
        if !s.contains(&ctx.season) {
            return false;
        }
    }
    if let Some(d) = &c.day_of_month {
        if !d.contains(&ctx.day) {
            return false;
        }
    }
    if let Some(w) = &c.weekday {
        if !w.contains(&ctx.weekday) {
            return false;
        }
    }
    if let Some(w) = &c.weather {
        if !w.iter().any(|&w| weather_matches(w, ctx.weather)) {
            return false;
        }
    }
    if let Some(h) = &c.heart_level {
        let own = h.npc.as_deref().is_none_or(|n| n == npc);
        let hearts = if own { ctx.hearts } else { 0 };
        if hearts < h.min {
            return false;
        }
    }
    if let Some(f) = &c.festival {
        if !ctx.festivals_today.iter().any(|x| x == f) {
            return false;
        }
    }
    if let Some(y) = &c.year {
        if y.min.is_some_and(|m| ctx.year < m) || y.max.is_some_and(|m| ctx.year > m) {
            return false;
        }
    }
    true
}

/// A rule asking for `rule` weather matches today's `now` weather.
/// `rain` also matches storms (the game treats storms as rain for schedules).
pub fn weather_matches(rule: Weather, now: Weather) -> bool {
    rule == now || (rule == Weather::Rain && now.is_rainy())
}

/// The matching rule with the lowest priority (first in input order on ties).
pub fn select_rule<'r>(rules: &'r [ScheduleRule], ctx: &Context<'_>) -> Option<&'r ScheduleRule> {
    let mut best: Option<&ScheduleRule> = None;
    for r in rules {
        if best.is_some_and(|b| b.priority <= r.priority) {
            continue;
        }
        if rule_matches(&r.conditions, &r.npc, ctx) {
            best = Some(r);
        }
    }
    best
}

/// Where in a rule's entry list a time falls.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Position {
    /// Index of the entry being followed; `None` = before the first entry.
    pub entry: Option<usize>,
    pub since: Option<u16>,
    pub until: Option<u16>,
}

/// Normalise a query time onto the game clock: 0..600 means after midnight
/// (e.g. 130 -> 2530) because the game day runs 6:00am .. 2:00am (2600).
pub fn normalize_time(t: u16) -> u16 {
    if t < 600 {
        t + 2400
    } else {
        t
    }
}

/// `entries` must be sorted by time (the pack compiler guarantees it).
pub fn position(entries: &[ScheduleEntry], time: u16) -> Position {
    let t = normalize_time(time);
    // Number of entries with time <= t.
    let n = entries.partition_point(|e| e.time <= t);
    Position {
        entry: n.checked_sub(1),
        since: n.checked_sub(1).map(|i| entries[i].time),
        until: entries.get(n).map(|e| e.time),
    }
}

/// Result of the pure lookup, before names are joined in.
#[derive(Debug, Clone, PartialEq)]
pub struct Resolved<'r> {
    pub rule: &'r ScheduleRule,
    pub location: String,
    pub x: Option<i32>,
    pub y: Option<i32>,
    pub note: Option<String>,
    pub since: Option<u16>,
    pub until: Option<u16>,
    /// `true` when before the first entry (NPC at home / first location).
    pub at_home: bool,
}

/// Full lookup. `home` is the NPC's home location id (entity ext `home`), used
/// before the first entry; without it the first entry's location is used.
/// Returns `None` when no rule matches or the matched rule has no entries.
pub fn evaluate<'r>(
    rules: &'r [ScheduleRule],
    ctx: &Context<'_>,
    time: u16,
    home: Option<&str>,
) -> Option<Resolved<'r>> {
    let rule = select_rule(rules, ctx)?;
    let first = rule.entries.first()?;
    let pos = position(&rule.entries, time);
    Some(match pos.entry {
        Some(i) => {
            let e = &rule.entries[i];
            Resolved {
                rule,
                location: e.location.clone(),
                x: e.x,
                y: e.y,
                note: e.note.clone(),
                since: pos.since,
                until: pos.until,
                at_home: false,
            }
        }
        None => Resolved {
            rule,
            location: home.unwrap_or(&first.location).to_string(),
            x: None,
            y: None,
            note: None,
            since: None,
            until: pos.until,
            at_home: true,
        },
    })
}

/// Parse a user-typed game time into HHMM: `930`, `0930`, `1800`, `9:30`,
/// `13:30`, `9:30am`, `1:30 pm`, `6am`, `12pm`, `12am` (= 2400), `1am` (= 2500).
/// Times between midnight and 6am map onto the game clock (2400..=2959).
pub fn parse_time(s: &str) -> Option<u16> {
    let s = s.trim().to_ascii_lowercase().replace(' ', "");
    let (body, suffix) = if let Some(b) = s.strip_suffix("am") {
        (b, Some(false))
    } else if let Some(b) = s.strip_suffix("pm") {
        (b, Some(true))
    } else {
        (s.as_str(), None)
    };
    if body.is_empty() || !body.chars().all(|c| c.is_ascii_digit() || c == ':') {
        return None;
    }
    let (h, m): (u16, u16) = if let Some((h, m)) = body.split_once(':') {
        if m.len() != 2 || h.is_empty() || h.len() > 2 {
            return None;
        }
        (h.parse().ok()?, m.parse().ok()?)
    } else if suffix.is_some() && body.len() <= 2 {
        (body.parse().ok()?, 0)
    } else {
        if body.len() < 3 || body.len() > 4 {
            return None;
        }
        let v: u16 = body.parse().ok()?;
        (v / 100, v % 100)
    };
    if m >= 60 {
        return None;
    }
    let h = match suffix {
        Some(pm) => {
            if !(1..=12).contains(&h) {
                return None;
            }
            match (pm, h) {
                (false, 12) => 24,
                (false, h) => h,
                (true, 12) => 12,
                (true, h) => h + 12,
            }
        }
        None => {
            if h > 29 {
                return None;
            }
            h
        }
    };
    Some(normalize_time(h * 100 + m))
}

/// Format HHMM for humans, e.g. 930 -> "9:30am", 2530 -> "1:30am".
pub fn format_time(t: u16) -> String {
    let h = (t / 100) % 24;
    let m = t % 100;
    let (h12, ampm) = match h {
        0 => (12, "am"),
        1..=11 => (h, "am"),
        12 => (12, "pm"),
        _ => (h - 12, "pm"),
    };
    format!("{h12}:{m:02}{ampm}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{HeartCondition, Provenance, SourceType, YearCondition};

    fn prov() -> Provenance {
        Provenance {
            source_url: "https://example.invalid/x".into(),
            source_type: SourceType::WikiApi,
            retrieved_at: "2026-12-19T00:00:00Z".into(),
            confidence: 1.0,
        }
    }

    fn entry(time: u16, loc: &str) -> ScheduleEntry {
        ScheduleEntry {
            time,
            location: loc.into(),
            x: Some(1),
            y: Some(2),
            note: None,
        }
    }

    fn rule(
        key: &str,
        priority: u32,
        conditions: Conditions,
        entries: Vec<ScheduleEntry>,
    ) -> ScheduleRule {
        ScheduleRule {
            id: format!("npc:a/{key}"),
            npc: "npc:a".into(),
            priority,
            label: key.into(),
            conditions,
            entries,
            provenance: prov(),
        }
    }

    fn rules() -> Vec<ScheduleRule> {
        vec![
            rule(
                "default",
                130,
                Conditions::default(),
                vec![entry(900, "location:town"), entry(1800, "location:saloon")],
            ),
            rule(
                "spring_mon",
                70,
                Conditions {
                    season: Some(vec![Season::Spring]),
                    weekday: Some(vec![Weekday::Mon]),
                    ..Default::default()
                },
                vec![entry(800, "location:park")],
            ),
            rule(
                "rain",
                50,
                Conditions {
                    weather: Some(vec![Weather::Rain]),
                    ..Default::default()
                },
                vec![entry(1000, "location:library")],
            ),
            rule(
                "spring_8",
                20,
                Conditions {
                    season: Some(vec![Season::Spring]),
                    day_of_month: Some(vec![8]),
                    ..Default::default()
                },
                vec![entry(1000, "location:clinic")],
            ),
            rule(
                "spring_mon_6",
                60,
                Conditions {
                    season: Some(vec![Season::Spring]),
                    weekday: Some(vec![Weekday::Mon]),
                    heart_level: Some(HeartCondition { npc: None, min: 6 }),
                    ..Default::default()
                },
                vec![entry(800, "location:beach")],
            ),
            rule(
                "egg",
                10,
                Conditions {
                    festival: Some("festival:egg".into()),
                    ..Default::default()
                },
                vec![entry(900, "location:square")],
            ),
            rule(
                "year2",
                100,
                Conditions {
                    year: Some(YearCondition {
                        min: Some(2),
                        max: None,
                    }),
                    ..Default::default()
                },
                vec![entry(700, "location:mine")],
            ),
        ]
    }

    fn eval(
        season: Season,
        day: u8,
        time: u16,
        weather: Weather,
        hearts: Option<u8>,
        year: Option<u32>,
        fest: &[String],
    ) -> Option<(String, String)> {
        let rs = rules();
        let ctx = Context::new(season, day, weather, hearts, year, fest);
        evaluate(&rs, &ctx, time, Some("location:home")).map(|r| (r.rule.label.clone(), r.location))
    }

    #[test]
    fn weekday_from_day() {
        assert_eq!(Weekday::from_day_of_month(1), Weekday::Mon);
        assert_eq!(Weekday::from_day_of_month(7), Weekday::Sun);
        assert_eq!(Weekday::from_day_of_month(8), Weekday::Mon);
        assert_eq!(Weekday::from_day_of_month(28), Weekday::Sun);
    }

    #[test]
    fn priority_order() {
        // Spring 1 is a Monday: spring_mon (70) beats default (130).
        assert_eq!(
            eval(Season::Spring, 1, 900, Weather::Sun, None, None, &[])
                .unwrap()
                .0,
            "spring_mon"
        );
        // Summer 1: only default matches.
        assert_eq!(
            eval(Season::Summer, 1, 900, Weather::Sun, None, None, &[])
                .unwrap()
                .0,
            "default"
        );
        // Rain (50) beats spring_mon (70).
        assert_eq!(
            eval(Season::Spring, 1, 1100, Weather::Rain, None, None, &[])
                .unwrap()
                .0,
            "rain"
        );
    }

    #[test]
    fn rain_matches_storm_but_not_sun_or_snow() {
        assert_eq!(
            eval(Season::Summer, 2, 1100, Weather::Storm, None, None, &[])
                .unwrap()
                .0,
            "rain"
        );
        assert_eq!(
            eval(Season::Summer, 2, 1100, Weather::Sun, None, None, &[])
                .unwrap()
                .0,
            "default"
        );
        assert_eq!(
            eval(Season::Winter, 2, 1100, Weather::Snow, None, None, &[])
                .unwrap()
                .0,
            "default"
        );
        assert!(weather_matches(Weather::Rain, Weather::Storm));
        assert!(!weather_matches(Weather::Storm, Weather::Rain));
    }

    #[test]
    fn date_override_beats_weekday_and_rain() {
        // Spring 8 is a Monday and it rains: spring_8 (20) wins.
        let r = eval(Season::Spring, 8, 1100, Weather::Rain, Some(10), None, &[]).unwrap();
        assert_eq!(r, ("spring_8".into(), "location:clinic".into()));
    }

    #[test]
    fn heart_threshold() {
        assert_eq!(
            eval(Season::Spring, 1, 900, Weather::Sun, Some(5), None, &[])
                .unwrap()
                .0,
            "spring_mon"
        );
        assert_eq!(
            eval(Season::Spring, 1, 900, Weather::Sun, Some(6), None, &[])
                .unwrap()
                .0,
            "spring_mon_6"
        );
        assert_eq!(
            eval(Season::Spring, 1, 900, Weather::Sun, Some(10), None, &[])
                .unwrap()
                .0,
            "spring_mon_6"
        );
        // Default hearts = 0.
        assert_eq!(
            eval(Season::Spring, 1, 900, Weather::Sun, None, None, &[])
                .unwrap()
                .0,
            "spring_mon"
        );
    }

    #[test]
    fn heart_condition_on_other_npc_counts_as_zero() {
        let c = Conditions {
            heart_level: Some(HeartCondition {
                npc: Some("npc:b".into()),
                min: 2,
            }),
            ..Default::default()
        };
        let ctx = Context::new(Season::Spring, 1, Weather::Sun, Some(10), None, &[]);
        assert!(!rule_matches(&c, "npc:a", &ctx));
        let c = Conditions {
            heart_level: Some(HeartCondition {
                npc: Some("npc:a".into()),
                min: 2,
            }),
            ..Default::default()
        };
        assert!(rule_matches(&c, "npc:a", &ctx));
    }

    #[test]
    fn festival_only_on_its_day() {
        let today = vec!["festival:egg".to_string()];
        assert_eq!(
            eval(Season::Spring, 13, 1000, Weather::Rain, None, None, &today)
                .unwrap()
                .0,
            "egg"
        );
        let other = vec!["festival:flower".to_string()];
        assert_eq!(
            eval(Season::Spring, 13, 1000, Weather::Sun, None, None, &other)
                .unwrap()
                .0,
            "default"
        );
        assert_eq!(
            eval(Season::Spring, 13, 1000, Weather::Sun, None, None, &[])
                .unwrap()
                .0,
            "default"
        );
    }

    #[test]
    fn year_condition() {
        assert_eq!(
            eval(Season::Summer, 2, 800, Weather::Sun, None, None, &[])
                .unwrap()
                .0,
            "default"
        );
        assert_eq!(
            eval(Season::Summer, 2, 800, Weather::Sun, None, Some(1), &[])
                .unwrap()
                .0,
            "default"
        );
        assert_eq!(
            eval(Season::Summer, 2, 800, Weather::Sun, None, Some(2), &[])
                .unwrap()
                .0,
            "year2"
        );
        let c = Conditions {
            year: Some(YearCondition {
                min: None,
                max: Some(1),
            }),
            ..Default::default()
        };
        let today: [String; 0] = [];
        assert!(rule_matches(
            &c,
            "npc:a",
            &Context::new(Season::Spring, 1, Weather::Sun, None, None, &today)
        ));
        assert!(!rule_matches(
            &c,
            "npc:a",
            &Context::new(Season::Spring, 1, Weather::Sun, None, Some(3), &today)
        ));
    }

    #[test]
    fn list_conditions_are_or() {
        let c = Conditions {
            season: Some(vec![Season::Summer, Season::Fall]),
            day_of_month: Some(vec![3, 10]),
            ..Default::default()
        };
        let ctx = |s, d| Context::new(s, d, Weather::Sun, None, None, &[]);
        assert!(rule_matches(&c, "npc:a", &ctx(Season::Fall, 10)));
        assert!(rule_matches(&c, "npc:a", &ctx(Season::Summer, 3)));
        assert!(!rule_matches(&c, "npc:a", &ctx(Season::Spring, 3)));
        assert!(!rule_matches(&c, "npc:a", &ctx(Season::Fall, 4)));
    }

    #[test]
    fn entries_since_until_and_home() {
        let rs = rules();
        let ctx = Context::new(Season::Summer, 2, Weather::Sun, None, None, &[]);
        // Before the first entry: home, since None, until = first entry.
        let r = evaluate(&rs, &ctx, 600, Some("location:home")).unwrap();
        assert_eq!(
            (r.location.as_str(), r.since, r.until, r.at_home),
            ("location:home", None, Some(900), true)
        );
        assert_eq!((r.x, r.y), (None, None));
        // Without a home: first entry's location.
        let r = evaluate(&rs, &ctx, 600, None).unwrap();
        assert_eq!(r.location, "location:town");
        // Exactly at an entry time.
        let r = evaluate(&rs, &ctx, 900, None).unwrap();
        assert_eq!(
            (r.location.as_str(), r.since, r.until),
            ("location:town", Some(900), Some(1800))
        );
        assert_eq!((r.x, r.y), (Some(1), Some(2)));
        // Between entries.
        let r = evaluate(&rs, &ctx, 1759, None).unwrap();
        assert_eq!(r.location, "location:town");
        // After the last entry, and after midnight (100 -> 2500).
        let r = evaluate(&rs, &ctx, 2200, None).unwrap();
        assert_eq!(
            (r.location.as_str(), r.since, r.until),
            ("location:saloon", Some(1800), None)
        );
        let r = evaluate(&rs, &ctx, 100, None).unwrap();
        assert_eq!(r.location, "location:saloon");
    }

    #[test]
    fn no_match_or_no_entries() {
        let rs = vec![rule(
            "spring",
            100,
            Conditions {
                season: Some(vec![Season::Spring]),
                ..Default::default()
            },
            vec![entry(900, "location:x")],
        )];
        let ctx = Context::new(Season::Fall, 1, Weather::Sun, None, None, &[]);
        assert!(evaluate(&rs, &ctx, 1000, None).is_none());
        let rs = vec![rule("default", 130, Conditions::default(), vec![])];
        assert!(evaluate(&rs, &ctx, 1000, None).is_none());
        assert!(evaluate(&[], &ctx, 1000, None).is_none());
    }

    #[test]
    fn equal_priority_first_wins() {
        let rs = vec![
            rule(
                "a",
                50,
                Conditions::default(),
                vec![entry(900, "location:a")],
            ),
            rule(
                "b",
                50,
                Conditions::default(),
                vec![entry(900, "location:b")],
            ),
        ];
        let ctx = Context::new(Season::Fall, 1, Weather::Sun, None, None, &[]);
        assert_eq!(select_rule(&rs, &ctx).unwrap().label, "a");
    }

    #[test]
    fn time_parsing() {
        assert_eq!(parse_time("930"), Some(930));
        assert_eq!(parse_time("0930"), Some(930));
        assert_eq!(parse_time("1800"), Some(1800));
        assert_eq!(parse_time("9:30"), Some(930));
        assert_eq!(parse_time("13:30"), Some(1330));
        assert_eq!(parse_time("9:30am"), Some(930));
        assert_eq!(parse_time("1:30 PM"), Some(1330));
        assert_eq!(parse_time("6am"), Some(600));
        assert_eq!(parse_time("12pm"), Some(1200));
        assert_eq!(parse_time("12am"), Some(2400));
        assert_eq!(parse_time("1:30am"), Some(2530));
        assert_eq!(parse_time("2500"), Some(2500));
        assert_eq!(parse_time("130"), Some(2530));
        assert_eq!(parse_time("9:75"), None);
        assert_eq!(parse_time("13pm"), None);
        assert_eq!(parse_time("noon"), None);
        assert_eq!(parse_time(""), None);
        assert_eq!(format_time(930), "9:30am");
        assert_eq!(format_time(1200), "12:00pm");
        assert_eq!(format_time(2530), "1:30am");
        assert_eq!(format_time(2400), "12:00am");
    }
}
