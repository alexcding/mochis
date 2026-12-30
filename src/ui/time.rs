//! Times, written the way a messenger does.
use chrono::{DateTime, Local, NaiveDate};
use rune::HourCycle;
use std::sync::atomic::{AtomicBool, Ordering};

static HALF_DAYS: AtomicBool = AtomicBool::new(false);

/// Follows the Mac's choice of a 12-hour or 24-hour clock.
pub fn set_clock(cycle: HourCycle) {
    HALF_DAYS.store(cycle == HourCycle::H12, Ordering::Relaxed)
}

pub fn read(stamp: &str) -> Option<DateTime<Local>> {
    Some(DateTime::parse_from_rfc3339(stamp).ok()?.with_timezone(&Local))
}

pub fn clock(at: DateTime<Local>) -> String {
    at.format(if HALF_DAYS.load(Ordering::Relaxed) { "%-I:%M %p" } else { "%H:%M" }).to_string()
}

/// None for today.
fn day(date: NaiveDate, today: NaiveDate) -> Option<String> {
    match (today - date).num_days() {
        0 => None,
        1 => Some("Yesterday".into()),
        2..=6 => Some(date.format("%A").to_string()),
        _ => Some(date.format("%-d %b").to_string()),
    }
}

/// For the chat: the day, unless it is today, and the time.
pub fn full(at: DateTime<Local>) -> String {
    match day(at.date_naive(), Local::now().date_naive()) {
        Some(day) => format!("{day} {}", clock(at)),
        None => format!("Today {}", clock(at)),
    }
}

/// For a list: the time today, or the day.
pub fn brief(at: DateTime<Local>) -> String {
    day(at.date_naive(), Local::now().date_naive()).unwrap_or_else(|| clock(at))
}

/// When a plan's limit starts over, from seconds since 1970.
pub fn from_seconds(seconds: u64) -> Option<DateTime<Local>> {
    Some(DateTime::from_timestamp(seconds as i64, 0)?.with_timezone(&Local))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn days_are_named_for_a_week() {
        let date = |d| NaiveDate::from_ymd_opt(2026, 1, d).unwrap();
        let named = |d| day(date(d), date(16));
        assert_eq!(named(16), None);
        assert_eq!(named(15).as_deref(), Some("Yesterday"));
        assert_eq!(named(12).as_deref(), Some("Monday"));
        assert_eq!(named(9).as_deref(), Some("9 Jan"));
    }
}
