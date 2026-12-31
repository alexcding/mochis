//! When a routine runs. Times are the user's own, in their time zone, so that 09:00 stays 09:00 across a change of
//! the clocks.
use chrono::{DateTime, Datelike, Duration, LocalResult, NaiveDate, NaiveTime, TimeZone, Utc, Weekday};
use chrono_tz::Tz;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Schedule {
    Hourly { minute: u32 },
    Daily { time: String },
    Weekdays { time: String },
    /// 0 is Sunday.
    Weekly { weekday: u32, time: String },
    Monthly { day: u32, time: String },
    Interval { amount: u32, unit: Unit },
    Once { date: String, time: String },
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Unit {
    #[serde(alias = "minute")]
    Minutes,
    #[serde(alias = "hour")]
    Hours,
    #[serde(alias = "day")]
    Days,
}

/// The longest a loop looks ahead for a day that fits, such as the 31st of a month.
const DAYS_AHEAD: i64 = 400;

fn time_of(text: &str) -> Option<NaiveTime> {
    NaiveTime::parse_from_str(text, "%H:%M").ok()
}

/// The moment a time of day is on a date there. A time the clocks skip moves to the first one that is; a time they
/// pass twice is the first of the two.
fn moment(tz: Tz, date: NaiveDate, time: NaiveTime) -> Option<DateTime<Utc>> {
    let mut at = date.and_time(time);
    for _ in 0..4 {
        match tz.from_local_datetime(&at) {
            LocalResult::Single(t) | LocalResult::Ambiguous(t, _) => return Some(t.with_timezone(&Utc)),
            LocalResult::None => at += Duration::minutes(30),
        }
    }
    None
}

impl Schedule {
    /// Whether the user could have meant it.
    pub fn check(&self) -> Result<(), &'static str> {
        let good = match self {
            Self::Hourly { minute } => *minute < 60,
            Self::Daily { time } | Self::Weekdays { time } => time_of(time).is_some(),
            Self::Weekly { weekday, time } => *weekday < 7 && time_of(time).is_some(),
            Self::Monthly { day, time } => (1..=31).contains(day) && time_of(time).is_some(),
            Self::Interval { amount, .. } => *amount > 0,
            Self::Once { date, time } => NaiveDate::parse_from_str(date, "%Y-%m-%d").is_ok() && time_of(time).is_some(),
        };
        if good { Ok(()) } else { Err("This schedule has no time that fits.") }
    }

    /// The first run after `after`. An interval counts from `from`, when the routine was made or changed.
    pub fn next(&self, tz: Tz, after: DateTime<Utc>, from: DateTime<Utc>) -> Option<DateTime<Utc>> {
        let local = after.with_timezone(&tz);
        let first_day = |fits: &dyn Fn(NaiveDate) -> bool, time: &str| {
            let time = time_of(time)?;
            (0..DAYS_AHEAD)
                .map(|n| local.date_naive() + Duration::days(n))
                .filter(|d| fits(*d))
                .filter_map(|d| moment(tz, d, time))
                .find(|t| *t > after)
        };
        match self {
            Self::Hourly { minute } => {
                let this_hour = local.date_naive().and_hms_opt(local.hour_of(), *minute, 0)?;
                (0..3).filter_map(|n| tz.from_local_datetime(&(this_hour + Duration::hours(n))).earliest()).map(|t| t.with_timezone(&Utc)).find(|t| *t > after)
            }
            Self::Daily { time } => first_day(&|_| true, time),
            Self::Weekdays { time } => first_day(&|d| !matches!(d.weekday(), Weekday::Sat | Weekday::Sun), time),
            Self::Weekly { weekday, time } => first_day(&|d| d.weekday().num_days_from_sunday() == *weekday, time),
            // A month without that day runs on its last one.
            Self::Monthly { day, time } => first_day(&|d| d.day() == (*day).min(last_day(d)), time),
            Self::Interval { amount, unit } => {
                let step = match unit {
                    Unit::Minutes => Duration::minutes(i64::from(*amount)),
                    Unit::Hours => Duration::hours(i64::from(*amount)),
                    Unit::Days => Duration::days(i64::from(*amount)),
                };
                let passed = (after - from).num_seconds().max(0) / step.num_seconds().max(1);
                Some(from + step * (passed as i32 + 1))
            }
            Self::Once { date, time } => {
                let at = moment(tz, NaiveDate::parse_from_str(date, "%Y-%m-%d").ok()?, time_of(time)?)?;
                (at > after).then_some(at)
            }
        }
    }
}

trait HourOf {
    fn hour_of(&self) -> u32;
}

impl HourOf for DateTime<Tz> {
    fn hour_of(&self) -> u32 {
        chrono::Timelike::hour(self)
    }
}

fn last_day(d: NaiveDate) -> u32 {
    let next_month = if d.month() == 12 { NaiveDate::from_ymd_opt(d.year() + 1, 1, 1) } else { NaiveDate::from_ymd_opt(d.year(), d.month() + 1, 1) };
    next_month.and_then(|n| n.pred_opt()).map_or(28, |l| l.day())
}

/// The time zone by its name, or UTC for one that isn't known.
pub fn zone(name: &str) -> Tz {
    name.parse().unwrap_or(Tz::UTC)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn at(text: &str) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339(text).unwrap().with_timezone(&Utc)
    }

    fn next(schedule: serde_json::Value, tz: &str, after: &str) -> String {
        let s: Schedule = serde_json::from_value(schedule).unwrap();
        s.next(zone(tz), at(after), at("2026-01-01T00:00:00Z")).map(|t| t.with_timezone(&zone(tz)).to_rfc3339()).unwrap_or_default()
    }

    #[test]
    fn times_are_the_users_own() {
        let oslo = "Europe/Oslo";
        assert_eq!(next(json!({"kind": "daily", "time": "09:00"}), oslo, "2026-03-02T07:00:00Z"), "2026-03-02T09:00:00+01:00");
        assert_eq!(next(json!({"kind": "daily", "time": "09:00"}), oslo, "2026-03-02T08:00:00Z"), "2026-03-03T09:00:00+01:00");
        // 09:00 stays 09:00 when the clocks go forward on 29 March.
        assert_eq!(next(json!({"kind": "daily", "time": "09:00"}), oslo, "2026-03-28T09:00:00Z"), "2026-03-29T09:00:00+02:00");
        // 02:30 isn't on the clock that night, so it runs at the first time that is.
        assert_eq!(next(json!({"kind": "daily", "time": "02:30"}), oslo, "2026-03-28T12:00:00Z"), "2026-03-29T03:00:00+02:00");
        assert_eq!(next(json!({"kind": "weekdays", "time": "08:00"}), "UTC", "2026-01-02T09:00:00Z"), "2026-01-05T08:00:00+00:00");
        assert_eq!(next(json!({"kind": "weekly", "weekday": 1, "time": "08:00"}), "UTC", "2026-01-01T00:00:00Z"), "2026-01-05T08:00:00+00:00");
        assert_eq!(next(json!({"kind": "hourly", "minute": 15}), "UTC", "2026-01-01T10:20:00Z"), "2026-01-01T11:15:00+00:00");
    }

    #[test]
    fn a_month_without_the_day_runs_on_its_last() {
        assert_eq!(next(json!({"kind": "monthly", "day": 31, "time": "10:00"}), "UTC", "2026-02-01T00:00:00Z"), "2026-02-28T10:00:00+00:00");
        assert_eq!(next(json!({"kind": "monthly", "day": 31, "time": "10:00"}), "UTC", "2026-03-01T00:00:00Z"), "2026-03-31T10:00:00+00:00");
    }

    #[test]
    fn an_interval_keeps_its_beat_and_once_is_once() {
        assert_eq!(next(json!({"kind": "interval", "amount": 90, "unit": "minutes"}), "UTC", "2026-01-01T02:00:00Z"), "2026-01-01T03:00:00+00:00");
        assert_eq!(next(json!({"kind": "interval", "amount": 2, "unit": "days"}), "UTC", "2025-01-01T00:00:00Z"), "2026-01-03T00:00:00+00:00");
        assert_eq!(next(json!({"kind": "once", "date": "2026-05-01", "time": "04:00"}), "UTC", "2026-01-01T00:00:00Z"), "2026-05-01T04:00:00+00:00");
        assert_eq!(next(json!({"kind": "once", "date": "2026-05-01", "time": "04:00"}), "UTC", "2026-06-01T00:00:00Z"), "");
    }

    #[test]
    fn a_schedule_must_make_sense() {
        let check = |v| serde_json::from_value::<Schedule>(v).unwrap().check();
        assert!(check(json!({"kind": "daily", "time": "25:00"})).is_err() && check(json!({"kind": "weekly", "weekday": 7, "time": "08:00"})).is_err());
        assert!(check(json!({"kind": "interval", "amount": 0, "unit": "hours"})).is_err() && check(json!({"kind": "monthly", "day": 31, "time": "08:00"})).is_ok());
        assert!(serde_json::from_value::<Schedule>(json!({"kind": "yearly"})).is_err());
    }
}
