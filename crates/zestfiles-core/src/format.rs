use chrono::format::{Item, StrftimeItems};
use chrono::{DateTime, Datelike, Local, TimeDelta, TimeZone, Timelike, Utc};
use serde::{Deserialize, Serialize};
use std::fmt::{Display, Write};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const CLOCK_SKEW: TimeDelta = TimeDelta::minutes(1);
const FRACTION_DIGITS: usize = 15;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Units {
    #[default]
    Binary,
    Decimal,
    Bytes,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum DateStyle {
    #[default]
    Relative,
    Iso,
    Long,
    Custom(String),
}

fn grouped(number: u64) -> String {
    let digits = number.to_string();
    let mut text = String::with_capacity(digits.len() + digits.len() / 3);
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            text.push(',');
        }
        text.push(digit);
    }
    text
}

fn three_digits(value: f64) -> String {
    let decimals = match value {
        value if value < 9.995 => 2,
        value if value < 99.95 => 1,
        _ => return format!("{value:.0}"),
    };
    let text = format!("{value:.decimals$}");
    text.trim_end_matches('0').trim_end_matches('.').to_string()
}

pub fn size(bytes: u64, units: Units) -> String {
    let (step, names) = match units {
        Units::Binary => (1024.0, ["KiB", "MiB", "GiB", "TiB", "PiB", "EiB"]),
        Units::Decimal => (1000.0, ["kB", "MB", "GB", "TB", "PB", "EB"]),
        Units::Bytes => return format!("{} B", grouped(bytes)),
    };
    let mut value = bytes as f64;
    if value < step {
        return format!("{bytes} B");
    }
    let mut unit = "B";
    for name in names {
        value /= step;
        unit = name;
        if value < 999.5 {
            break;
        }
    }
    format!("{} {unit}", three_digits(value))
}

pub(crate) fn utc(time: SystemTime) -> Option<DateTime<Utc>> {
    let (seconds, nanos) = match time.duration_since(UNIX_EPOCH) {
        Ok(after) => (i64::try_from(after.as_secs()).ok()?, after.subsec_nanos()),
        Err(error) => {
            let before = error.duration();
            let seconds = i64::try_from(before.as_secs()).ok()?.checked_neg()?;
            match before.subsec_nanos() {
                0 => (seconds, 0),
                nanos => (seconds.checked_sub(1)?, 1_000_000_000 - nanos),
            }
        }
    };
    DateTime::from_timestamp(seconds, nanos).filter(|time| time.year().abs() < 10_000)
}

pub fn is_date_format(format: &str) -> bool {
    !StrftimeItems::new(format).any(|item| matches!(item, Item::Error))
}

pub fn date(time: SystemTime, style: &DateStyle, now: SystemTime) -> String {
    date_in(time, style, now, &Local)
}

fn date_in<Zone>(time: SystemTime, style: &DateStyle, now: SystemTime, zone: &Zone) -> String
where
    Zone: TimeZone,
    Zone::Offset: Display,
{
    let Some(time) = utc(time).map(|time| time.with_timezone(zone)) else {
        return "Unknown".into();
    };
    match style {
        DateStyle::Relative => match utc(now) {
            Some(now) => relative(&time, &now.with_timezone(zone)),
            None => long(&time),
        },
        DateStyle::Iso => iso(&time),
        DateStyle::Long => long(&time),
        DateStyle::Custom(format) => {
            let mut text = String::new();
            if write!(text, "{}", time.format(format)).is_err() || text.trim().is_empty() {
                iso(&time)
            } else {
                text
            }
        }
    }
}

fn iso<Zone>(time: &DateTime<Zone>) -> String
where
    Zone: TimeZone,
    Zone::Offset: Display,
{
    time.format("%Y-%m-%d %H:%M").to_string()
}

fn long<Zone>(time: &DateTime<Zone>) -> String
where
    Zone: TimeZone,
    Zone::Offset: Display,
{
    time.format("%-d %B %Y %H:%M").to_string()
}

fn relative<Zone>(time: &DateTime<Zone>, now: &DateTime<Zone>) -> String
where
    Zone: TimeZone,
    Zone::Offset: Display,
{
    let age = now.clone().signed_duration_since(time.clone());
    if age < -CLOCK_SKEW {
        return long(time);
    }
    let minutes = age.num_minutes();
    if minutes < 1 {
        return "Just now".into();
    }
    if minutes < 60 {
        return format!("{} ago", count(minutes as usize, "minute", "minutes"));
    }
    let clock = format!("{:02}:{:02}", time.hour(), time.minute());
    let days = now
        .date_naive()
        .signed_duration_since(time.date_naive())
        .num_days();
    match days {
        ..=0 => format!("Today {clock}"),
        1 => format!("Yesterday {clock}"),
        2..=6 => format!("{} {clock}", time.format("%A")),
        _ if time.year() == now.year() => format!("{} {clock}", time.format("%-d %b")),
        _ => time.format("%-d %b %Y").to_string(),
    }
}

pub fn duration(length: Duration) -> String {
    let mut seconds = length.as_secs();
    if length.subsec_millis() >= 500 || (seconds == 0 && !length.is_zero()) {
        seconds = seconds.saturating_add(1);
    }
    let (first, second) = match seconds {
        0..60 => return format!("{seconds} s"),
        60..3600 => ((seconds / 60, "min"), (seconds % 60, "s")),
        3600..86400 => ((seconds / 3600, "h"), (seconds % 3600 / 60, "min")),
        _ => ((seconds / 86400, "d"), (seconds % 86400 / 3600, "h")),
    };
    let mut text = format!("{} {}", grouped(first.0), first.1);
    if second.0 > 0 {
        text.push_str(&format!(" {} {}", second.0, second.1));
    }
    text
}

pub fn permissions(mode: u32) -> String {
    let mut text = String::with_capacity(9);
    for (shift, special, letter) in [(6, 0o4000, 's'), (3, 0o2000, 's'), (0, 0o1000, 't')] {
        let bits = mode >> shift;
        text.push(if bits & 4 != 0 { 'r' } else { '-' });
        text.push(if bits & 2 != 0 { 'w' } else { '-' });
        text.push(match (mode & special != 0, bits & 1 != 0) {
            (true, true) => letter,
            (true, false) => letter.to_ascii_uppercase(),
            (false, true) => 'x',
            (false, false) => '-',
        });
    }
    text
}

pub fn count(amount: usize, singular: &str, plural: &str) -> String {
    let word = if amount == 1 { singular } else { plural };
    format!("{} {word}", grouped(amount as u64))
}

fn without_separators(number: &str) -> Option<String> {
    let Some((first, rest)) = number.split_once(',') else {
        return Some(number.to_string());
    };
    let (whole, fraction) = rest.split_once('.').unwrap_or((rest, ""));
    if (1..=3).contains(&first.len()) && whole.split(',').all(|group| group.len() == 3) {
        return Some(number.replace(',', ""));
    }
    (fraction.is_empty() && !rest.contains([',', '.'])).then(|| format!("{first}.{rest}"))
}

pub fn parse_size(text: &str) -> Option<u64> {
    let text = text.trim();
    let end = text
        .find(|character: char| !character.is_ascii_digit() && !matches!(character, '.' | ','))
        .unwrap_or(text.len());
    let number = without_separators(&text[..end])?;
    let (whole, fraction) = number.split_once('.').unwrap_or((&number, ""));
    if whole.is_empty() && fraction.is_empty() || fraction.contains('.') {
        return None;
    }
    let unit = text[end..].trim().to_ascii_lowercase();
    let unit = match unit.as_str() {
        "byte" | "bytes" => "",
        unit => unit.strip_suffix('b').unwrap_or(unit),
    };
    let (prefix, step) = match unit.strip_suffix('i') {
        Some(prefix) if !prefix.is_empty() => (prefix, 1024_u128),
        _ => (unit, 1000),
    };
    let power = match prefix {
        "" => 0,
        "k" => 1,
        "m" => 2,
        "g" => 3,
        "t" => 4,
        "p" => 5,
        "e" => 6,
        _ => return None,
    };
    let multiplier = step.pow(power);
    let whole: u64 = if whole.is_empty() {
        0
    } else {
        whole.parse().ok()?
    };
    let digits = &fraction[..fraction.len().min(FRACTION_DIGITS)];
    let part: u128 = if digits.is_empty() {
        0
    } else {
        digits.parse().ok()?
    };
    let bytes =
        u128::from(whole) * multiplier + part * multiplier / 10_u128.pow(digits.len() as u32);
    u64::try_from(bytes).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::FixedOffset;

    fn at(text: &str) -> SystemTime {
        DateTime::parse_from_rfc3339(text).unwrap().into()
    }

    fn zone() -> FixedOffset {
        FixedOffset::east_opt(2 * 3600).unwrap()
    }

    fn show(time: &str, style: DateStyle, now: &str) -> String {
        date_in(at(time), &style, at(now), &zone())
    }

    fn recent(time: &str) -> String {
        show(time, DateStyle::Relative, "2026-06-18T15:00:00+02:00")
    }

    #[test]
    fn binary_sizes_have_at_most_three_digits() {
        for (bytes, text) in [
            (0, "0 B"),
            (1, "1 B"),
            (999, "999 B"),
            (1023, "1023 B"),
            (1024, "1 KiB"),
            (1536, "1.5 KiB"),
            (1300, "1.27 KiB"),
            (10 * 1024, "10 KiB"),
            (10 * 1024 + 512, "10.5 KiB"),
            (123 * 1024 + 400, "123 KiB"),
            (12 * 1024 * 1024, "12 MiB"),
            (1000 * 1024, "0.98 MiB"),
            (1024 * 1024 - 1, "1 MiB"),
            (5 << 30, "5 GiB"),
            (3 << 40, "3 TiB"),
            (7 << 50, "7 PiB"),
            (u64::MAX, "16 EiB"),
        ] {
            assert_eq!(size(bytes, Units::Binary), text, "{bytes}");
        }
    }

    #[test]
    fn decimal_sizes_use_powers_of_a_thousand() {
        for (bytes, text) in [
            (0, "0 B"),
            (999, "999 B"),
            (1000, "1 kB"),
            (1500, "1.5 kB"),
            (999_499, "999 kB"),
            (999_999, "1 MB"),
            (9_996, "10 kB"),
            (99_960, "100 kB"),
            (12_300_000, "12.3 MB"),
            (4_000_000_000, "4 GB"),
            (2_000_000_000_000, "2 TB"),
            (1_250_000_000_000_000, "1.25 PB"),
            (u64::MAX, "18.4 EB"),
        ] {
            assert_eq!(size(bytes, Units::Decimal), text, "{bytes}");
        }
    }

    #[test]
    fn byte_sizes_are_exact_and_grouped() {
        for (bytes, text) in [
            (0, "0 B"),
            (12, "12 B"),
            (123, "123 B"),
            (1234, "1,234 B"),
            (1_234_567, "1,234,567 B"),
            (u64::MAX, "18,446,744,073,709,551,615 B"),
        ] {
            assert_eq!(size(bytes, Units::Bytes), text);
        }
    }

    #[test]
    fn sizes_never_exceed_three_digits_above_bytes() {
        let mut bytes = 1024_u64;
        while bytes < u64::MAX / 3 {
            for units in [Units::Binary, Units::Decimal] {
                let text = size(bytes, units);
                let number = text.split(' ').next().unwrap();
                let digits = number.chars().filter(char::is_ascii_digit).count();
                assert!(digits <= 3 || text.ends_with(" B"), "{text}");
                assert!(!number.contains('.') || !number.ends_with('0'), "{text}");
            }
            bytes += bytes / 20 + 1;
        }
    }

    #[test]
    fn relative_dates_for_the_last_hour() {
        assert_eq!(recent("2026-06-18T15:00:00+02:00"), "Just now");
        assert_eq!(recent("2026-06-18T14:59:01+02:00"), "Just now");
        assert_eq!(recent("2026-06-18T14:59:00+02:00"), "1 minute ago");
        assert_eq!(recent("2026-06-18T14:55:00+02:00"), "5 minutes ago");
        assert_eq!(recent("2026-06-18T14:00:01+02:00"), "59 minutes ago");
    }

    #[test]
    fn relative_dates_by_calendar_day() {
        assert_eq!(recent("2026-06-18T14:00:00+02:00"), "Today 14:00");
        assert_eq!(recent("2026-06-18T00:00:00+02:00"), "Today 00:00");
        assert_eq!(recent("2026-06-17T23:59:59+02:00"), "Yesterday 23:59");
        assert_eq!(recent("2026-06-17T00:00:00+02:00"), "Yesterday 00:00");
        assert_eq!(recent("2026-06-16T09:12:00+02:00"), "Tuesday 09:12");
        assert_eq!(recent("2026-06-12T09:12:00+02:00"), "Friday 09:12");
        assert_eq!(recent("2026-06-11T09:12:00+02:00"), "11 Jun 09:12");
        assert_eq!(recent("2026-03-02T14:03:00+02:00"), "2 Mar 14:03");
        assert_eq!(recent("2024-03-12T14:03:00+02:00"), "12 Mar 2024");
        assert_eq!(recent("1960-01-01T00:00:00+02:00"), "1 Jan 1960");
    }

    #[test]
    fn minutes_win_over_the_day_change() {
        let now = "2026-01-01T00:10:00+02:00";
        assert_eq!(
            show("2025-12-31T23:55:00+02:00", DateStyle::Relative, now),
            "15 minutes ago"
        );
        assert_eq!(
            show("2025-12-31T22:55:00+02:00", DateStyle::Relative, now),
            "Yesterday 22:55"
        );
        assert_eq!(
            show("2025-12-20T22:55:00+02:00", DateStyle::Relative, now),
            "20 Dec 2025"
        );
    }

    #[test]
    fn days_follow_the_zone() {
        assert_eq!(recent("2026-06-17T22:30:00Z"), "Today 00:30");
        let west = FixedOffset::west_opt(5 * 3600).unwrap();
        assert_eq!(
            date_in(
                at("2026-06-17T22:30:00Z"),
                &DateStyle::Relative,
                at("2026-06-18T13:00:00Z"),
                &west
            ),
            "Yesterday 17:30"
        );
    }

    #[test]
    fn future_dates_are_shown_in_full() {
        assert_eq!(recent("2026-06-18T15:00:40+02:00"), "Just now");
        assert_eq!(recent("2026-06-18T15:02:00+02:00"), "18 June 2026 15:02");
        assert_eq!(recent("2031-01-02T03:04:00+02:00"), "2 January 2031 03:04");
    }

    #[test]
    fn fixed_styles() {
        let now = "2026-06-18T15:00:00+02:00";
        let time = "2026-12-25T01:30:59+02:00";
        assert_eq!(show(time, DateStyle::Iso, now), "2026-12-25 01:30");
        assert_eq!(show(time, DateStyle::Long, now), "25 December 2026 01:30");
        assert_eq!(
            show(time, DateStyle::Custom("%d/%m/%y %Hh".into()), now),
            "25/12/26 01h"
        );
    }

    #[test]
    fn bad_custom_formats_fall_back_to_iso() {
        let now = "2026-06-18T15:00:00+02:00";
        let time = "2026-12-25T01:30:00+02:00";
        for format in ["%", "%Q", "%d %", "%-", "%!", "", "  ", "%9999d"] {
            let text = show(time, DateStyle::Custom(format.into()), now);
            assert_eq!(text, "2026-12-25 01:30", "{format:?}");
        }
    }

    #[test]
    fn extreme_times_do_not_panic() {
        let far = UNIX_EPOCH.checked_add(Duration::from_secs(i64::MAX as u64));
        let past = UNIX_EPOCH.checked_sub(Duration::from_secs(i64::MAX as u64));
        for time in [far, past].into_iter().flatten() {
            for style in [
                DateStyle::Relative,
                DateStyle::Iso,
                DateStyle::Long,
                DateStyle::Custom("%c".into()),
            ] {
                assert_eq!(date_in(time, &style, UNIX_EPOCH, &zone()), "Unknown");
                assert_eq!(date(time, &style, UNIX_EPOCH), "Unknown");
                assert!(!date_in(UNIX_EPOCH, &style, time, &zone()).is_empty());
            }
        }
        let before = UNIX_EPOCH - Duration::from_millis(1500);
        assert_eq!(utc(before).unwrap().timestamp_millis(), -1500);
    }

    #[test]
    fn date_formats_are_checked() {
        for format in ["", "%Y-%m-%d", "%d.%m.%Y %H:%M", "plain", "100%%"] {
            assert!(is_date_format(format), "{format}");
        }
        for format in ["%", "%Y-%", "%Q"] {
            assert!(!is_date_format(format), "{format}");
        }
    }

    #[test]
    fn local_dates_use_the_same_layout() {
        let text = date(UNIX_EPOCH, &DateStyle::Iso, UNIX_EPOCH);
        assert_eq!(text.len(), "1970-01-01 00:00".len());
    }

    #[test]
    fn durations_show_two_parts() {
        for (seconds, text) in [
            (0, "0 s"),
            (5, "5 s"),
            (59, "59 s"),
            (60, "1 min"),
            (200, "3 min 20 s"),
            (3599, "59 min 59 s"),
            (3600, "1 h"),
            (7500, "2 h 5 min"),
            (7530, "2 h 5 min"),
            (86_400, "1 d"),
            (100_000, "1 d 3 h"),
            (86_400_000, "1,000 d"),
        ] {
            assert_eq!(duration(Duration::from_secs(seconds)), text);
        }
        assert_eq!(duration(Duration::from_millis(5)), "1 s");
        assert_eq!(duration(Duration::from_millis(1400)), "1 s");
        assert_eq!(duration(Duration::from_millis(1500)), "2 s");
        assert_eq!(duration(Duration::from_millis(59_900)), "1 min");
        assert!(duration(Duration::MAX).contains(" d"));
    }

    #[test]
    fn permission_letters() {
        for (mode, text) in [
            (0o755, "rwxr-xr-x"),
            (0o644, "rw-r--r--"),
            (0o000, "---------"),
            (0o777, "rwxrwxrwx"),
            (0o4755, "rwsr-xr-x"),
            (0o4644, "rwSr--r--"),
            (0o2755, "rwxr-sr-x"),
            (0o2644, "rw-r-Sr--"),
            (0o1777, "rwxrwxrwt"),
            (0o1666, "rw-rw-rwT"),
            (0o7000, "--S--S--T"),
            (0o100_644, "rw-r--r--"),
        ] {
            assert_eq!(permissions(mode), text, "{mode:o}");
        }
    }

    #[test]
    fn counts_use_the_right_word() {
        assert_eq!(count(0, "item", "items"), "0 items");
        assert_eq!(count(1, "item", "items"), "1 item");
        assert_eq!(count(2, "folder", "folders"), "2 folders");
        assert_eq!(count(1234, "item", "items"), "1,234 items");
        assert_eq!(count(1_000_000, "item", "items"), "1,000,000 items");
    }

    #[test]
    fn sizes_are_parsed() {
        for (text, bytes) in [
            ("42", 42),
            (" 42 ", 42),
            ("0", 0),
            ("42 B", 42),
            ("42 bytes", 42),
            ("1 byte", 1),
            ("300k", 300_000),
            ("300 kB", 300_000),
            ("300KB", 300_000),
            ("1 KiB", 1024),
            ("1ki", 1024),
            ("10 MB", 10_000_000),
            ("10M", 10_000_000),
            ("1.5GiB", 1_610_612_736),
            ("1,5 GB", 1_500_000_000),
            (".5 MB", 500_000),
            ("5. kB", 5000),
            ("2 TB", 2_000_000_000_000),
            ("1 TiB", 1 << 40),
            ("1 PB", 1_000_000_000_000_000),
            ("1 EiB", 1 << 60),
            ("1,234", 1234),
            ("1,234,567 B", 1_234_567),
            ("1,234.5 kB", 1_234_500),
            ("0.1 kB", 100),
            ("0.3333333333333333333333333333 kB", 333),
            ("18446744073709551615", u64::MAX),
        ] {
            assert_eq!(parse_size(text), Some(bytes), "{text}");
        }
    }

    #[test]
    fn nonsense_sizes_are_rejected() {
        for text in [
            "",
            " ",
            "MB",
            ".",
            ",",
            "-5",
            "+5",
            "1.2.3",
            "1,23,456",
            "1,2.3",
            "5 XB",
            "5 i",
            "5 ib",
            "1e3",
            "inf",
            "nan",
            "5 MB 3",
            "18446744073709551616",
            "16 EiB",
            "99999999999999999999 EB",
            "٣ MB",
        ] {
            assert_eq!(parse_size(text), None, "{text}");
        }
    }

    #[test]
    fn exact_sizes_survive_a_round_trip() {
        for bytes in [0, 1, 999, 1000, 1024, 123_456_789, u64::MAX] {
            assert_eq!(parse_size(&size(bytes, Units::Bytes)), Some(bytes));
        }
    }
}
