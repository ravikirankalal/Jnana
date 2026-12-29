//! Oracle datetime format models (`NLS_DATE_FORMAT`,
//! `NLS_TIMESTAMP_FORMAT`, `NLS_TIMESTAMP_TZ_FORMAT`) applied to the
//! values the driver reads, so the terminal prints dates and timestamps as
//! SQL*Plus does with the session's formats. The driver's text is
//! `YYYY-MM-DD HH24:MI:SS[.FF9][ ±TZH:TZM]`.

/// A value read from the driver.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Moment {
    year: i32,
    month: u32,
    day: u32,
    hour: u32,
    minute: u32,
    second: u32,
    nanos: u32,
    /// The fractional digits the text has: the column's precision (the
    /// driver writes as many as it declares), which `FF` shows.
    digits: usize,
    /// Minutes east of UTC (TIMESTAMP WITH TIME ZONE).
    offset: i32,
}

fn parse(text: &str) -> Option<Moment> {
    let text = text.trim();
    let (date, rest) = text.split_once(' ')?;
    let mut d = date.splitn(3, '-');
    let year: i32 = d.next()?.parse().ok()?;
    let month: u32 = d.next()?.parse().ok()?;
    let day: u32 = d.next()?.parse().ok()?;
    let (time, zone) = match rest.split_once(' ') {
        Some((t, z)) => (t, Some(z)),
        None => (rest, None),
    };
    let (hms, frac) = match time.split_once('.') {
        Some((h, f)) => (h, Some(f)),
        None => (time, None),
    };
    let mut t = hms.splitn(3, ':');
    let hour: u32 = t.next()?.parse().ok()?;
    let minute: u32 = t.next()?.parse().ok()?;
    let second: u32 = t.next()?.parse().ok()?;
    let nanos = match frac {
        Some(f) if !f.is_empty() && f.len() <= 9 && f.bytes().all(|b| b.is_ascii_digit()) => format!("{f:0<9}").parse().ok()?,
        Some(_) => return None,
        None => 0,
    };
    let offset = match zone {
        Some(z) => {
            let sign = match z.chars().next()? {
                '+' => 1,
                '-' => -1,
                _ => return None,
            };
            let (h, m) = z[1..].split_once(':')?;
            sign * (h.parse::<i32>().ok()? * 60 + m.parse::<i32>().ok()?)
        }
        None => 0,
    };
    let valid = (1..=12).contains(&month) && (1..=31).contains(&day) && hour < 24 && minute < 60 && second < 60;
    let digits = frac.map_or(0, str::len);
    valid.then_some(Moment { year, month, day, hour, minute, second, nanos, digits, offset })
}

/// Days since 1970-01-01 (proleptic Gregorian).
fn days_from_civil(y: i32, m: u32, d: u32) -> i64 {
    let y = i64::from(y) - i64::from(m <= 2);
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let m = i64::from(m);
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + i64::from(d) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

fn is_leap(y: i32) -> bool {
    (y % 4 == 0 && y % 100 != 0) || y % 400 == 0
}

fn day_of_year(m: &Moment) -> u32 {
    const BEFORE: [u32; 12] = [0, 31, 59, 90, 120, 151, 181, 212, 243, 273, 304, 334];
    BEFORE[m.month as usize - 1] + m.day + u32::from(m.month > 2 && is_leap(m.year))
}

/// 0 = Sunday.
fn weekday(m: &Moment) -> u32 {
    (days_from_civil(m.year, m.month, m.day) + 4).rem_euclid(7) as u32
}

const MONTHS: [&str; 12] = ["JANUARY", "FEBRUARY", "MARCH", "APRIL", "MAY", "JUNE", "JULY", "AUGUST", "SEPTEMBER", "OCTOBER", "NOVEMBER", "DECEMBER"];
const DAYS: [&str; 7] = ["SUNDAY", "MONDAY", "TUESDAY", "WEDNESDAY", "THURSDAY", "FRIDAY", "SATURDAY"];

/// The format elements, longest first where one is a prefix of another.
const ELEMENTS: &[&str] = &[
    "SYYYY", "SSSSS", "MONTH", "A.M.", "P.M.", "YYYY", "RRRR", "HH24", "HH12", "FF1", "FF2", "FF3", "FF4", "FF5", "FF6", "FF7", "FF8",
    "FF9", "YYY", "DDD", "DAY", "TZH", "TZM", "TZR", "TZD", "MON", "YY", "RR", "MM", "DD", "DY", "HH", "MI", "SS", "FF", "AM", "PM", "FM",
    "FX", "CC", "WW", "Y", "D", "X", "J", "Q", "W",
];

/// How a word element is cased: as the model writes it (`MON`, `Mon`, `mon`).
fn cased(word: &str, model: &str) -> String {
    let mut c = model.chars().filter(|c| c.is_alphabetic());
    match (c.next(), c.next()) {
        (Some(a), _) if a.is_lowercase() => word.to_lowercase(),
        (Some(_), Some(b)) if b.is_lowercase() => {
            let lower = word.to_lowercase();
            let mut out: String = lower.chars().take(1).flat_map(char::to_uppercase).collect();
            out.push_str(&lower[1..]);
            out
        }
        _ => word.to_string(),
    }
}

/// `text` (the driver's value) written with the Oracle format `model`;
/// `None` when the value or the model is one this can't read (the value
/// is then shown as the driver wrote it).
pub(crate) fn format(text: &str, model: &str) -> Option<String> {
    let m = parse(text)?;
    let chars: Vec<char> = model.chars().collect();
    let mut out = String::new();
    let mut fill = true;
    let mut i = 0;
    let num = |out: &mut String, v: i64, width: usize, fill: bool| {
        if fill { out.push_str(&format!("{v:0width$}")) } else { out.push_str(&v.to_string()) }
    };
    let word = |out: &mut String, w: &str, src: &str, width: usize, fill: bool| {
        let w = cased(w, src);
        if fill { out.push_str(&format!("{w:<width$}")) } else { out.push_str(&w) }
    };
    while i < chars.len() {
        let c = chars[i];
        if c == '"' {
            let end = chars[i + 1..].iter().position(|&c| c == '"').map_or(chars.len(), |p| i + 1 + p);
            out.extend(&chars[i + 1..end]);
            i = end + 1;
            continue;
        }
        if !c.is_alphanumeric() {
            out.push(c);
            i += 1;
            continue;
        }
        let rest: String = chars[i..].iter().collect::<String>();
        let up = rest.to_ascii_uppercase();
        let el = ELEMENTS.iter().find(|e| up.starts_with(**e))?;
        let src: String = chars[i..i + el.chars().count()].iter().collect();
        i += el.chars().count();
        let h12 = if m.hour % 12 == 0 { 12 } else { m.hour % 12 };
        match *el {
            "SYYYY" | "YYYY" | "RRRR" => num(&mut out, i64::from(m.year), 4, fill),
            "YYY" => num(&mut out, i64::from(m.year.rem_euclid(1000)), 3, fill),
            "YY" | "RR" => num(&mut out, i64::from(m.year.rem_euclid(100)), 2, fill),
            "Y" => num(&mut out, i64::from(m.year.rem_euclid(10)), 1, fill),
            "CC" => num(&mut out, i64::from((m.year + 99) / 100), 2, fill),
            "Q" => num(&mut out, i64::from((m.month - 1) / 3 + 1), 1, fill),
            "MM" => num(&mut out, i64::from(m.month), 2, fill),
            "MONTH" => word(&mut out, MONTHS[m.month as usize - 1], &src, 9, fill),
            "MON" => word(&mut out, &MONTHS[m.month as usize - 1][..3], &src, 3, fill),
            "WW" => num(&mut out, i64::from((day_of_year(&m) - 1) / 7 + 1), 2, fill),
            "W" => num(&mut out, i64::from((m.day - 1) / 7 + 1), 1, fill),
            "DDD" => num(&mut out, i64::from(day_of_year(&m)), 3, fill),
            "DD" => num(&mut out, i64::from(m.day), 2, fill),
            "D" => num(&mut out, i64::from(weekday(&m) + 1), 1, fill),
            "DAY" => word(&mut out, DAYS[weekday(&m) as usize], &src, 9, fill),
            "DY" => word(&mut out, &DAYS[weekday(&m) as usize][..3], &src, 3, fill),
            "J" => num(&mut out, days_from_civil(m.year, m.month, m.day) + 2_440_588, 7, fill),
            "HH" | "HH12" => num(&mut out, i64::from(h12), 2, fill),
            "HH24" => num(&mut out, i64::from(m.hour), 2, fill),
            "MI" => num(&mut out, i64::from(m.minute), 2, fill),
            "SS" => num(&mut out, i64::from(m.second), 2, fill),
            "SSSSS" => num(&mut out, i64::from(m.hour * 3600 + m.minute * 60 + m.second), 5, fill),
            // As SQL*Plus: the column's own precision.
            "FF" => out.push_str(&format!("{:09}", m.nanos)[..m.digits]),
            ff if ff.starts_with("FF") => {
                let n: usize = ff[2..].parse().ok()?;
                out.push_str(&format!("{:09}", m.nanos)[..n]);
            }
            "AM" | "PM" => out.push_str(&cased(if m.hour < 12 { "AM" } else { "PM" }, &src)),
            "A.M." | "P.M." => out.push_str(&cased(if m.hour < 12 { "A.M." } else { "P.M." }, &src)),
            "X" => out.push('.'),
            "TZH" => out.push_str(&format!("{}{:02}", if m.offset < 0 { '-' } else { '+' }, m.offset.abs() / 60)),
            "TZM" => out.push_str(&format!("{:02}", m.offset.abs() % 60)),
            "TZR" => out.push_str(&format!("{}{:02}:{:02}", if m.offset < 0 { '-' } else { '+' }, m.offset.abs() / 60, m.offset.abs() % 60)),
            "TZD" => {}
            "FM" => fill = !fill,
            "FX" => {}
            _ => return None,
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::format;

    #[test]
    fn timestamps_follow_the_session_format() {
        let ts = "2026-12-04 15:43:23.368983";
        assert_eq!(format(ts, "YYYY-MM-DD HH24:MI:SS.FF3").as_deref(), Some("2026-12-04 15:43:23.368"));
        assert_eq!(format(ts, "YYYY-MM-DD HH24:MI:SSXFF").as_deref(), Some("2026-12-04 15:43:23.368983"));
        assert_eq!(format(ts, "DD-MON-RR HH.MI.SSXFF AM").as_deref(), Some("04-DEC-26 03.43.23.368983 PM"));
        assert_eq!(format(ts, "fmDay, Month DD, YYYY").as_deref(), Some("Friday, December 4, 2026"));
        assert_eq!(format(ts, "Dy \"at\" HH24:MI").as_deref(), Some("Fri at 15:43"));
        // TIMESTAMP WITH TIME ZONE: the offset (none in the text: UTC).
        assert_eq!(format("2026-12-04 18:31:49.407978", "YYYY-MM-DD HH24:MI:SS.FF3 TZH:TZM").as_deref(), Some("2026-12-04 18:31:49.407 +00:00"));
        assert_eq!(format("2026-12-04 18:31:49.407978 +05:30", "YYYY-MM-DD HH24:MI:SS.FF3 TZR").as_deref(), Some("2026-12-04 18:31:49.407 +05:30"));
        assert_eq!(format("2026-12-04 18:31:49.4 -03:00", "HH24:MI TZH:TZM").as_deref(), Some("18:31 -03:00"));
        // FF: as many digits as the column's precision (the text's).
        assert_eq!(format("2026-12-09 05:57:00.502318", "YYYY-MM-DD HH24:MI:SS.FF TZH:TZM").as_deref(), Some("2026-12-09 05:57:00.502318 +00:00"));
        assert_eq!(format("2026-12-09 05:57:00.502", "HH24:MI:SS.FF").as_deref(), Some("05:57:00.502"));
        assert_eq!(format("2026-12-09 05:57:00.502318000", "SS.FF").as_deref(), Some("00.502318000"));
        assert_eq!(format("2026-12-09 05:57:00.123456789", "SS.FF").as_deref(), Some("00.123456789"));
        assert_eq!(format("2026-12-09 05:57:00.123456789", "SS.FF6").as_deref(), Some("00.123456"), "the format asked for six");
        assert_eq!(format("2026-12-09 05:57:00", "SS.FF").as_deref(), Some("00."));
        // DATE.
        assert_eq!(format("2026-02-28 00:05:09", "DD-MON-RR").as_deref(), Some("28-FEB-26"));
        assert_eq!(format("2024-12-31 00:05:09", "DDD J").as_deref(), Some("366 2460676"));
        // What this can't read stays as the driver wrote it.
        assert_eq!(format(ts, "YYYY-MM-DD BOGUS"), None);
        assert_eq!(format("not a date", "YYYY"), None);
    }
}
