//! Pure-Rust RFC-3339 timestamp utilities for manifest expiration and sync timestamps.

use crate::error::RepositoryError;
use std::time::{SystemTime, UNIX_EPOCH};

/// Returns the current UTC time as Unix epoch seconds.
pub fn now_unix_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// Formats a Unix epoch timestamp (seconds) as an RFC-3339 UTC string (`YYYY-MM-DDTHH:MM:SSZ`).
pub fn format_unix_rfc3339(secs: i64) -> String {
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let hour = rem / 3600;
    let minute = (rem % 3600) / 60;
    let second = rem % 60;
    let (year, month, day) = civil_from_days(days);
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}Z")
}

/// Returns the current UTC time formatted as RFC-3339.
pub fn now_rfc3339() -> String {
    format_unix_rfc3339(now_unix_secs())
}

/// Parses an RFC-3339 timestamp (e.g. `2026-11-28T00:00:00Z` or with offset/fractional seconds)
/// into Unix epoch seconds.
pub fn parse_rfc3339_unix(input: &str) -> Result<i64, RepositoryError> {
    let s = input.trim();
    let t_pos = s
        .find(['T', 't', ' '])
        .ok_or_else(|| RepositoryError::Validation(format!("Invalid RFC-3339 timestamp: '{input}'")))?;
    let (date_part, rest) = s.split_at(t_pos);
    let time_and_tz = &rest[1..];

    let date_nums: Vec<&str> = date_part.split('-').collect();
    if date_nums.len() != 3 {
        return Err(RepositoryError::Validation(format!(
            "Invalid date in timestamp: '{input}'"
        )));
    }
    let year: i64 = date_nums[0]
        .parse()
        .map_err(|_| RepositoryError::Validation(format!("Invalid year in '{input}'")))?;
    let month: u32 = date_nums[1]
        .parse()
        .map_err(|_| RepositoryError::Validation(format!("Invalid month in '{input}'")))?;
    let day: u32 = date_nums[2]
        .parse()
        .map_err(|_| RepositoryError::Validation(format!("Invalid day in '{input}'")))?;

    if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return Err(RepositoryError::Validation(format!(
            "Out-of-range date in '{input}'"
        )));
    }

    let (time_part, offset_secs) = if let Some(stripped) = time_and_tz.strip_suffix(['Z', 'z']) {
        (stripped, 0i64)
    } else if let Some(pos) = time_and_tz.rfind(['+', '-']) {
        let (t, tz) = time_and_tz.split_at(pos);
        let sign = if tz.starts_with('-') { -1i64 } else { 1i64 };
        let tz_body = &tz[1..];
        let tz_parts: Vec<&str> = tz_body.split(':').collect();
        if tz_parts.len() != 2 {
            return Err(RepositoryError::Validation(format!(
                "Invalid timezone offset in '{input}'"
            )));
        }
        let tz_h: i64 = tz_parts[0]
            .parse()
            .map_err(|_| RepositoryError::Validation(format!("Invalid tz hour in '{input}'")))?;
        let tz_m: i64 = tz_parts[1]
            .parse()
            .map_err(|_| RepositoryError::Validation(format!("Invalid tz minute in '{input}'")))?;
        (t, sign * (tz_h * 3600 + tz_m * 60))
    } else {
        return Err(RepositoryError::Validation(format!(
            "Missing timezone in RFC-3339 timestamp: '{input}'"
        )));
    };

    let main_time = time_part.split('.').next().unwrap_or(time_part);
    let time_nums: Vec<&str> = main_time.split(':').collect();
    if time_nums.len() != 3 {
        return Err(RepositoryError::Validation(format!(
            "Invalid time in timestamp: '{input}'"
        )));
    }
    let hour: i64 = time_nums[0]
        .parse()
        .map_err(|_| RepositoryError::Validation(format!("Invalid hour in '{input}'")))?;
    let minute: i64 = time_nums[1]
        .parse()
        .map_err(|_| RepositoryError::Validation(format!("Invalid minute in '{input}'")))?;
    let second: i64 = time_nums[2]
        .parse()
        .map_err(|_| RepositoryError::Validation(format!("Invalid second in '{input}'")))?;

    if !(0..=23).contains(&hour) || !(0..=59).contains(&minute) || !(0..=60).contains(&second) {
        return Err(RepositoryError::Validation(format!(
            "Out-of-range time in '{input}'"
        )));
    }

    let days = days_from_civil(year, month as i64, day as i64);
    Ok(days * 86_400 + hour * 3600 + minute * 60 + second - offset_secs)
}

/// Checks whether an optional `expires_at` RFC-3339 timestamp is expired relative to `now_secs`.
pub fn is_expired(expires_at: Option<&str>, now_secs: i64) -> Result<bool, RepositoryError> {
    match expires_at {
        Some(ts) => {
            let exp_secs = parse_rfc3339_unix(ts)?;
            Ok(now_secs >= exp_secs)
        }
        None => Ok(false),
    }
}

/// Howard Hinnant's algorithm: days since 1970-01-01 from proleptic Gregorian date.
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let y = year - if month <= 2 { 1 } else { 0 };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let doy = (153 * (month + if month > 2 { -3 } else { 9 }) + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// Howard Hinnant's algorithm: proleptic Gregorian `(year, month, day)` from days since 1970-01-01.
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = mp + if mp < 10 { 3 } else { -9 };
    let year = y + if m <= 2 { 1 } else { 0 };
    (year, m as u32, d as u32)
}
