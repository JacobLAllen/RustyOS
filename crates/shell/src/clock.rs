//! Menu bar clock and calendar date helpers without external date crates.

use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClockInfo {
    pub text: String,
    /// Seconds until the displayed minute changes.
    pub seconds_to_next: u64,
    /// UTC Unix timestamp used to build `text`.
    pub unix_secs: u64,
}

pub const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];
pub const MONTH_NAMES: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];
pub const WEEKDAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
pub const WEEKDAY_NAMES: [&str; 7] = [
    "Sunday",
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
];

/// Civil date parts in UTC.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DateParts {
    pub year: i64,
    pub month: u32,
    pub day: u32,
    /// 0 = Sunday through 6 = Saturday.
    pub weekday: usize,
}

/// Convert days since 1970-01-01 to a civil date (UTC).
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let year = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if month <= 2 { year + 1 } else { year }, month, day)
}

/// Convert a civil date to days since 1970-01-01 (UTC).
fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
    let year = year - i64::from(month <= 2);
    let era = if year >= 0 { year } else { year - 399 } / 400;
    let yoe = (year - era * 400) as u64;
    let mp = if month > 2 { month - 3 } else { month + 9 } as u64;
    let doy = (153 * mp + 2) / 5 + day as u64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe as i64 - 719_468
}

/// Convert a UTC Unix timestamp to a civil date.
pub fn date_from_unix(secs: u64) -> DateParts {
    let days = (secs / 86_400) as i64;
    let (year, month, day) = civil_from_days(days);
    DateParts {
        year,
        month,
        day,
        weekday: weekday_from_days(days),
    }
}

fn weekday_from_days(days: i64) -> usize {
    ((days + 4).rem_euclid(7)) as usize
}

/// Weekday index (0 = Sunday) for a civil date.
pub fn weekday_for_date(year: i64, month: u32, day: u32) -> usize {
    weekday_from_days(days_from_civil(year, month, day))
}

pub fn is_leap_year(year: i64) -> bool {
    (year % 4 == 0 && year % 100 != 0) || year % 400 == 0
}

pub fn days_in_month(year: i64, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            if is_leap_year(year) {
                29
            } else {
                28
            }
        }
        _ => 30,
    }
}

/// Move a `(year, month)` pair by `delta` months.
pub fn shift_month(year: i64, month: u32, delta: i32) -> (i64, u32) {
    let index = year * 12 + i64::from(month.saturating_sub(1)) + i64::from(delta);
    let new_year = index.div_euclid(12);
    let new_month = index.rem_euclid(12) as u32 + 1;
    (new_year, new_month)
}

/// Month title such as "December 2026".
pub fn month_label(year: i64, month: u32) -> String {
    let name = MONTH_NAMES[(month.clamp(1, 12) - 1) as usize];
    format!("{name} {year}")
}

/// Short date such as "Thu, 19 December 2026".
pub fn long_date(year: i64, month: u32, day: u32) -> String {
    let weekday = weekday_for_date(year, month, day);
    let name = MONTH_NAMES[(month.clamp(1, 12) - 1) as usize];
    format!("{}, {day} {name} {year}", WEEKDAYS[weekday])
}

/// Format a Unix timestamp with a caller-provided UTC offset in minutes.
pub fn format_time(secs: u64, offset_minutes: i32, use_24h: bool) -> String {
    let shifted = (secs as i64 + i64::from(offset_minutes) * 60).rem_euclid(86_400) as u64;
    let hour24 = shifted / 3600;
    let minute = (shifted % 3600) / 60;
    if use_24h {
        format!("{hour24:02}:{minute:02}")
    } else {
        let hour12 = match hour24 % 12 {
            0 => 12,
            h => h,
        };
        let ampm = if hour24 < 12 { "AM" } else { "PM" };
        format!("{hour12}:{minute:02} {ampm}")
    }
}

/// Format a Unix timestamp (seconds, UTC) with the chosen clock options.
pub fn format_clock(secs: u64, use_24h: bool, show_date: bool) -> ClockInfo {
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    let second = rem % 60;
    let (_, month, day) = civil_from_days(days);
    let weekday = WEEKDAYS[weekday_from_days(days)];
    let date_prefix = if show_date {
        format!("{} {} {}  ", weekday, day, MONTHS[(month - 1) as usize])
    } else {
        String::new()
    };
    let time_text = format_time(secs, 0, use_24h);
    ClockInfo {
        text: format!("{date_prefix}{time_text}"),
        seconds_to_next: 60 - second.min(59),
        unix_secs: secs,
    }
}

/// Format a Unix timestamp (seconds, UTC) for the default menu bar clock:
/// 12-hour time with the weekday, day, and month.
pub fn clock_from_unix(secs: u64) -> ClockInfo {
    format_clock(secs, false, true)
}

/// Current UTC Unix timestamp in seconds.
pub fn current_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Current UTC clock text and seconds until the next minute change.
pub fn now() -> ClockInfo {
    clock_from_unix(current_unix())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_epoch_as_thursday_midnight() {
        let info = clock_from_unix(0);
        assert_eq!(info.text, "Thu 1 Jan  12:00 AM");
        assert_eq!(info.seconds_to_next, 60);
    }

    #[test]
    fn formats_known_2024_timestamp() {
        // 2024-01-01 00:00:00 UTC was a Monday.
        let info = clock_from_unix(1_704_067_200);
        assert_eq!(info.text, "Mon 1 Jan  12:00 AM");
    }

    #[test]
    fn afternoon_time_and_minute_countdown() {
        // 1970-01-01 13:05:30 UTC.
        let info = clock_from_unix(13 * 3600 + 5 * 60 + 30);
        assert_eq!(info.text, "Thu 1 Jan  1:05 PM");
        assert_eq!(info.seconds_to_next, 30);
    }

    #[test]
    fn clock_options_change_time_and_date_format() {
        let secs = 13 * 3600 + 5 * 60;
        let full_24h = format_clock(secs, true, true);
        assert_eq!(full_24h.text, "Thu 1 Jan  13:05");
        let time_only_24h = format_clock(secs, true, false);
        assert_eq!(time_only_24h.text, "13:05");
        let time_only_12h = format_clock(secs, false, false);
        assert_eq!(time_only_12h.text, "1:05 PM");
        assert_eq!(time_only_12h.unix_secs, secs);
    }

    #[test]
    fn civil_dates_round_trip_and_handle_leap_years() {
        assert_eq!(days_from_civil(1970, 1, 1), 0);
        assert_eq!(days_from_civil(2026, 12, 19), 20_806);
        let date = date_from_unix(1_797_638_400); // 2026-12-19 00:00:00 UTC
        assert_eq!(
            date,
            DateParts {
                year: 2026,
                month: 12,
                day: 19,
                weekday: 6
            }
        );
        assert_eq!(long_date(2026, 12, 19), "Sat, 19 December 2026");
        assert_eq!(month_label(2026, 12), "December 2026");
        assert!(is_leap_year(2024));
        assert!(!is_leap_year(2100));
        assert!(is_leap_year(2000));
        assert_eq!(days_in_month(2024, 2), 29);
        assert_eq!(days_in_month(2026, 2), 28);
    }

    #[test]
    fn month_shift_crosses_year_boundaries() {
        assert_eq!(shift_month(2026, 12, 1), (2027, 1));
        assert_eq!(shift_month(2026, 1, -1), (2025, 12));
        assert_eq!(shift_month(2026, 6, 0), (2026, 6));
        assert_eq!(shift_month(2026, 1, -13), (2024, 12));
        assert_eq!(weekday_for_date(1970, 1, 1), 4);
        assert_eq!(weekday_for_date(2024, 1, 1), 1);
        assert_eq!(format_time(13 * 3600 + 5 * 60, 0, true), "13:05");
        assert_eq!(format_time(13 * 3600 + 5 * 60, 120, false), "3:05 PM");
    }
}
