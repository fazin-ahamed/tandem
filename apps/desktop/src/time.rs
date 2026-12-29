// SPDX-License-Identifier: AGPL-3.0-only
//! Times and lengths in words.

use crate::recorder::{HOUR, MINUTE};
use chrono::{DateTime, Datelike, Local, TimeZone, Timelike};
use std::sync::LazyLock;

/// 45m, 2h, 2h 20m.
pub fn length(ms: i64) -> String {
    let minutes = (ms + MINUTE / 2) / MINUTE;
    match (minutes / 60, minutes % 60) {
        (0, m) => format!("{m}m"),
        (h, 0) => format!("{h}h"),
        (h, m) => format!("{h}h {m}m"),
    }
}

fn local(ms: i64) -> DateTime<Local> {
    Local
        .timestamp_millis_opt(ms)
        .earliest()
        .unwrap_or_else(Local::now)
}

/// Whether this computer's language writes 2:30 PM. Only Linux says so in the environment; elsewhere assume it does.
static TWELVE: LazyLock<bool> = LazyLock::new(|| {
    let set = |name| std::env::var(name).ok().filter(|v| !v.is_empty());
    let language = set("LC_ALL")
        .or_else(|| set("LC_TIME"))
        .or_else(|| set("LANG"));
    language.is_none_or(|l| twelve(&l))
});

fn twelve(language: &str) -> bool {
    let place = language.split(['.', '@']).next().unwrap_or("");
    matches!(place, "C" | "POSIX" | "en")
        || place
            .strip_prefix("en_")
            .is_some_and(|c| !matches!(c, "GB" | "IE" | "ZA" | "DK" | "DE" | "SE"))
}

/// 2:20 PM, or 14:20.
pub fn clock(ms: i64) -> String {
    written(local(ms), *TWELVE)
}

fn written(t: DateTime<Local>, twelve: bool) -> String {
    if !twelve {
        return format!("{:02}:{:02}", t.hour(), t.minute());
    }
    let (afternoon, hour) = t.hour12();
    let half = if afternoon { "PM" } else { "AM" };
    match t.minute() {
        0 => format!("{hour} {half}"),
        m => format!("{hour}:{m:02} {half}"),
    }
}

/// The hours along the bottom of a chart: 2 PM, or 14.
pub fn hour(ms: i64) -> String {
    if *TWELVE {
        clock(ms)
    } else {
        local(ms).hour().to_string()
    }
}

pub fn between(from: i64, to: i64) -> String {
    format!("{} to {}", clock(from), clock(to))
}

pub fn weekday(ms: i64) -> String {
    local(ms).format("%A").to_string()
}

/// Mon 28
pub fn short(ms: i64) -> String {
    local(ms).format("%a %-d").to_string()
}

/// Monday 28 December
pub fn date(ms: i64) -> String {
    local(ms).format("%A %-d %B").to_string()
}

/// 28 December
pub fn day_month(ms: i64) -> String {
    local(ms).format("%-d %B").to_string()
}

pub fn day_of_month(ms: i64) -> u32 {
    local(ms).day()
}

/// Monday is 0.
pub fn weekday_index(ms: i64) -> usize {
    local(ms).weekday().num_days_from_monday() as usize
}

/// The start of the day this falls in.
pub fn midnight(ms: i64) -> i64 {
    let day = local(ms).date_naive().and_hms_opt(0, 0, 0);
    let start = day.and_then(|d| Local.from_local_datetime(&d).earliest());
    start.map_or(ms, |d| d.timestamp_millis())
}

pub fn ago(then: i64, now: i64) -> String {
    let past = (now - then).max(0);
    let many = |n: i64, one: &str| format!("{n} {one}{} ago", if n == 1 { "" } else { "s" });
    match past {
        ..MINUTE => "just now".to_owned(),
        MINUTE..HOUR => format!("{} min ago", past / MINUTE),
        _ if past < 24 * HOUR => many(past / HOUR, "hour"),
        _ => many(past / (24 * HOUR), "day"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lengths_round_to_the_nearest_minute() {
        let said = [0, 29_999, 30_000, 45 * MINUTE, 2 * HOUR, 140 * MINUTE].map(length);
        assert_eq!(said, ["0m", "0m", "1m", "45m", "2h", "2h 20m"]);
    }

    #[test]
    fn the_clock_follows_the_language() {
        let at = Local.with_ymd_and_hms(2026, 12, 28, 14, 5, 0).unwrap();
        assert_eq!(written(at, true), "2:05 PM");
        assert_eq!(written(at, false), "14:05");
        assert!(twelve("en_US.UTF-8") && twelve("C.UTF-8") && twelve("en_IN"));
        assert!(!twelve("de_DE.UTF-8") && !twelve("en_GB.UTF-8"));
    }

    #[test]
    fn ago_counts_down_to_the_right_unit() {
        let now = 100 * 24 * HOUR;
        let said = [30_000, 5 * MINUTE, HOUR, 49 * HOUR].map(|p| ago(now - p, now));
        assert_eq!(said, ["just now", "5 min ago", "1 hour ago", "2 days ago"]);
    }
}
