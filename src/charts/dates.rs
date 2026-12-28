//! Dates as milliseconds from the start of 1970, read and written in the ways
//! Mermaid does. Nothing here knows of time zones.

pub type Time = i64;

pub const MINUTE: Time = 60_000;
pub const HOUR: Time = 60 * MINUTE;
pub const DAY: Time = 24 * HOUR;

const MONTHS: [&str; 12] = [
    "January", "February", "March", "April", "May", "June", "July", "August", "September", "October",
    "November", "December",
];
const DAYS: [&str; 7] =
    ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];

/// Days from the start of 1970 to a date. A year is counted from March, so that
/// a leap day is its last.
fn days_to(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let of_year = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
    year * 365 + year.div_euclid(4) - year.div_euclid(100) + year.div_euclid(400) + of_year - 719_468
}

/// The year, the month and the day of a time.
fn date_of(time: Time) -> (i64, i64, i64) {
    let days = time.div_euclid(DAY) + 719_468;
    let era = days.div_euclid(146_097);
    let of_era = days.rem_euclid(146_097);
    let year = (of_era - of_era / 1_460 + of_era / 36_524 - of_era / 146_096) / 365;
    let of_year = of_era - (365 * year + year / 4 - year / 100);
    let month = (5 * of_year + 2) / 153;
    let day = of_year - (153 * month + 2) / 5 + 1;
    let month = if month < 10 { month + 3 } else { month - 9 };
    (year + era * 400 + (month <= 2) as i64, month, day)
}

fn days_in(year: i64, month: i64) -> i64 {
    let (next_year, next) = if month == 12 { (year + 1, 1) } else { (year, month + 1) };
    days_to(next_year, next, 1) - days_to(year, month, 1)
}

/// Sunday is 0.
pub fn weekday(time: Time) -> usize {
    (time.div_euclid(DAY) + 4).rem_euclid(7) as usize
}

/// The months from the start of the year 0.
pub fn month_of(time: Time) -> i64 {
    let (year, month, _) = date_of(time);
    year * 12 + month - 1
}

pub fn first_of_month(month: i64) -> Time {
    days_to(month.div_euclid(12), month.rem_euclid(12) + 1, 1) * DAY
}

/// A time after another by a number of `unit`s: `M` is a month and `m` a minute.
pub fn add(time: Time, number: f64, unit: &str) -> Time {
    let by = |unit: Time| time.saturating_add((number * unit as f64) as Time).min(i64::MAX / 4);
    match unit {
        "ms" => by(1),
        "s" => by(1_000),
        "m" => by(MINUTE),
        "h" => by(HOUR),
        "w" => by(7 * DAY),
        "M" | "y" => {
            let months = (number * if unit == "y" { 12.0 } else { 1.0 }).min(1e6) as i64;
            let (month, day) = (month_of(time) + months, date_of(time).2);
            let last = days_in(month.div_euclid(12), month.rem_euclid(12) + 1);
            first_of_month(month) + (day.min(last) - 1) * DAY + time.rem_euclid(DAY)
        }
        _ => by(DAY),
    }
}

/// Reads a time in a format such as `YYYY-MM-DD HH:mm`; nothing where the text
/// is not in it, or names a day that does not exist.
pub fn parse(text: &str, format: &str) -> Option<Time> {
    let (mut year, mut month, mut day) = (1970, 1, 1);
    let mut clock = 0;
    let mut is_afternoon = None;
    let (mut text, mut format) = (text.trim(), format.trim());
    if matches!(format, "X" | "x") {
        let number: f64 = text.parse().ok()?;
        return Some((number * if format == "X" { 1000.0 } else { 1.0 }) as Time);
    }
    // Longer names come before those they begin with.
    const NAMES: [&str; 19] = [
        "YYYY", "YY", "MMMM", "MMM", "MM", "M", "DD", "Do", "D", "HH", "H", "hh", "h", "mm", "m", "ss", "s",
        "SSS", "A",
    ];
    while let Some(first) = format.chars().next() {
        let name = NAMES.iter().find(|name| format.starts_with(**name));
        let Some(name) = name else {
            // Anything else stands for itself.
            text = text.strip_prefix(first)?;
            format = &format[first.len_utf8()..];
            continue;
        };
        format = &format[name.len()..];
        if matches!(*name, "MMMM" | "MMM") {
            let is_month = |full: &&str| {
                let word = if *name == "MMM" { &full[..3] } else { full };
                text.get(..word.len()).is_some_and(|start| start.eq_ignore_ascii_case(word))
            };
            let at = MONTHS.iter().position(is_month)?;
            month = at as i64 + 1;
            text = &text[if *name == "MMM" { 3 } else { MONTHS[at].len() }..];
            continue;
        }
        if *name == "A" {
            let half = text.get(..2)?.to_ascii_lowercase();
            is_afternoon = Some(match half.as_str() {
                "am" => false,
                "pm" => true,
                _ => return None,
            });
            text = &text[2..];
            continue;
        }
        let most = match *name {
            "YYYY" => 4,
            "SSS" => 3,
            _ => 2,
        };
        let digits = text.bytes().take(most).take_while(u8::is_ascii_digit).count();
        // A name of several letters has as many digits.
        if digits == 0 || (name.len() > 1 && *name != "Do" && digits != name.len()) {
            return None;
        }
        let number: i64 = text[..digits].parse().ok()?;
        text = &text[digits..];
        match *name {
            "YYYY" => year = number,
            "YY" => year = if number > 68 { 1900 + number } else { 2000 + number },
            "MM" | "M" => month = number,
            "DD" | "D" => day = number,
            "Do" => {
                day = number;
                text = text.get(2..)?;
            }
            "HH" | "H" | "hh" | "h" if number < 24 => clock += number * HOUR,
            "mm" | "m" if number < 60 => clock += number * MINUTE,
            "ss" | "s" if number < 60 => clock += number * 1_000,
            "SSS" => clock += number,
            _ => return None,
        }
    }
    let is_date = (1..=12).contains(&month) && (1..=days_in(year, month)).contains(&day);
    if !text.is_empty() || !is_date {
        return None;
    }
    let is_late = clock >= 12 * HOUR;
    match is_afternoon {
        Some(true) if !is_late => clock += 12 * HOUR,
        Some(false) if is_late => clock -= 12 * HOUR,
        _ => {}
    }
    Some(days_to(year, month, day) * DAY + clock)
}

/// Writes a time in a format such as `%e %b %Y`, as d3 does.
pub fn write(time: Time, format: &str) -> String {
    let (year, month, day) = date_of(time);
    let clock = time.rem_euclid(DAY);
    let (hour, minute) = (clock / HOUR, clock / MINUTE % 60);
    let half = if hour % 12 == 0 { 12 } else { hour % 12 };
    let mut out = String::new();
    let mut letters = format.chars();
    while let Some(letter) = letters.next() {
        if letter != '%' {
            out.push(letter);
            continue;
        }
        let mut name = letters.next();
        // `%-d` is `%d` without its zero.
        let is_bare = name == Some('-');
        if is_bare {
            name = letters.next();
        }
        let two = |number: i64| if is_bare { number.to_string() } else { format!("{number:02}") };
        out.push_str(&match name {
            Some('Y') => year.to_string(),
            Some('y') => two(year.rem_euclid(100)),
            Some('m') => two(month),
            Some('d') => two(day),
            Some('e') => day.to_string(),
            Some('H') => two(hour),
            Some('I') => two(half),
            Some('M') => two(minute),
            Some('S') => two(clock / 1_000 % 60),
            Some('p') => if hour < 12 { "AM" } else { "PM" }.to_string(),
            Some('B') => MONTHS[month as usize - 1].to_string(),
            Some('b') => MONTHS[month as usize - 1][..3].to_string(),
            Some('A') => DAYS[weekday(time)].to_string(),
            Some('a') => DAYS[weekday(time)][..3].to_string(),
            Some('j') => format!("{:03}", time.div_euclid(DAY) - days_to(year, 1, 1) + 1),
            Some('W' | 'V' | 'U') => {
                two((time.div_euclid(DAY) - days_to(year, 1, 1) + (weekday(days_to(year, 1, 1) * DAY) as i64 + 6) % 7) / 7 + 1)
            }
            Some('%') => "%".to_string(),
            _ => String::new(),
        });
    }
    out
}

/// How long something lasts, in the largest unit that says it whole.
pub fn span(time: Time) -> String {
    let (number, unit) = [(DAY, "day"), (HOUR, "hour"), (MINUTE, "minute"), (1_000, "second")]
        .into_iter()
        .find(|(unit, _)| time % unit == 0)
        .map_or((time, "millisecond"), |(unit, name)| (time / unit, name));
    format!("{number} {unit}{}", if number == 1 { "" } else { "s" })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_day_has_its_date_and_every_date_its_day() {
        for days in (-800_000..800_000).step_by(37) {
            let (year, month, day) = date_of(days * DAY);
            assert_eq!(days_to(year, month, day), days);
            assert!((1..=days_in(year, month)).contains(&day));
        }
        assert_eq!(date_of(0), (1970, 1, 1));
        assert_eq!(write(parse("2024-02-29", "YYYY-MM-DD").unwrap(), "%a %d %B %Y, %j"), "Thu 29 February 2024, 060");
    }

    #[test]
    fn a_time_is_read_in_its_own_format_and_no_other() {
        let day = parse("2026-03-09", "YYYY-MM-DD").unwrap();
        for (text, format) in [
            ("09/03/2026", "DD/MM/YYYY"),
            ("9 Mar 26", "D MMM YY"),
            ("March 9th 2026", "MMMM Do YYYY"),
            ("1773014400", "X"),
        ] {
            assert_eq!(parse(text, format), Some(day), "{text}");
        }
        assert_eq!(parse("2026-03-09 02:30 PM", "YYYY-MM-DD hh:mm A"), Some(day + 14 * HOUR + 30 * MINUTE));
        assert_eq!(parse("12:05 am", "hh:mm A"), Some(5 * MINUTE));
        for text in ["2026-3-9", "2026-02-30", "2026-13-01", "2026-03-09x", "3d", "", "é026"] {
            assert_eq!(parse(text, "YYYY-MM-DD"), None, "{text}");
        }
    }

    #[test]
    fn a_month_after_the_last_of_january_is_the_last_of_february() {
        let last = parse("2026-01-31", "YYYY-MM-DD").unwrap();
        assert_eq!(write(add(last, 1.0, "M"), "%Y-%m-%d"), "2026-02-28");
        assert_eq!(write(add(last, 1.5, "d"), "%Y-%m-%d %H:%M"), "2026-02-01 12:00");
        assert_eq!((span(3 * DAY), span(HOUR), span(90 * MINUTE)), ("3 days".into(), "1 hour".into(), "90 minutes".into()));
    }
}
