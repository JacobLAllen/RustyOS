//! Menu bar clock formatting without external date crates.

use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClockInfo {
    pub text: String,
    /// Seconds until the displayed minute changes.
    pub seconds_to_next: u64,
    /// UTC Unix timestamp used to build `text`.
    pub unix_secs: u64,
}

const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];
const WEEKDAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];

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

/// Format a Unix timestamp (seconds, UTC) with the chosen clock options.
pub fn format_clock(secs: u64, use_24h: bool, show_date: bool) -> ClockInfo {
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    let hour24 = rem / 3600;
    let minute = (rem % 3600) / 60;
    let second = rem % 60;
    let (_, month, day) = civil_from_days(days);
    let weekday = WEEKDAYS[((days + 4).rem_euclid(7)) as usize];
    let date_prefix = if show_date {
        format!("{} {} {}  ", weekday, day, MONTHS[(month - 1) as usize])
    } else {
        String::new()
    };
    let time_text = if use_24h {
        format!("{hour24:02}:{minute:02}")
    } else {
        let hour12 = match hour24 % 12 {
            0 => 12,
            h => h,
        };
        let ampm = if hour24 < 12 { "AM" } else { "PM" };
        format!("{hour12}:{minute:02} {ampm}")
    };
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

/// Current UTC clock text and seconds until the next minute change.
pub fn now() -> ClockInfo {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    clock_from_unix(secs)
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
}
