//! jnana patch: Oracle INTERVAL YEAR TO MONTH and DAY TO SECOND from their
//! wire form, as text Oracle reads back (`+01-02`, `+01 02:03:04.500000`).
//!
//! Every field is biased so negative values sort first: the years, days and
//! fraction by 0x80000000, the months, hours, minutes and seconds by 60. A
//! negative interval has every field negative (or zero).

const BIAS: i64 = 0x8000_0000;

fn biased_u32(data: &[u8], at: usize) -> i64 {
    i64::from(u32::from_be_bytes([data[at], data[at + 1], data[at + 2], data[at + 3]])) - BIAS
}

/// An INTERVAL YEAR TO MONTH; `None` when the bytes are not one.
pub fn interval_ym_text(data: &[u8]) -> Option<String> {
    if data.len() != 5 {
        return None;
    }
    let (years, months) = (biased_u32(data, 0), i64::from(data[4]) - 60);
    let sign = if years < 0 || months < 0 { '-' } else { '+' };
    Some(format!("{sign}{:02}-{:02}", years.abs(), months.abs()))
}

/// An INTERVAL DAY TO SECOND, with the column's fraction digits (`scale`; 6
/// when unknown), and more when the value has more; `None` when the bytes are
/// not one.
pub fn interval_ds_text(data: &[u8], scale: i16) -> Option<String> {
    if data.len() != 11 {
        return None;
    }
    let days = biased_u32(data, 0);
    let [hours, minutes, seconds] = [data[4], data[5], data[6]].map(|b| i64::from(b) - 60);
    let nanos = biased_u32(data, 7);
    let negative = [days, hours, minutes, seconds, nanos].iter().any(|&v| v < 0);
    let sign = if negative { '-' } else { '+' };
    let mut text = format!(
        "{sign}{:02} {:02}:{:02}:{:02}",
        days.abs(),
        hours.abs(),
        minutes.abs(),
        seconds.abs()
    );
    let fraction = format!("{:09}", nanos.abs());
    let scale = if (0..=9).contains(&scale) { scale as usize } else { 6 };
    let digits = scale.max(fraction.trim_end_matches('0').len()).min(9);
    if digits > 0 {
        text.push('.');
        text.push_str(&fraction[..digits]);
    }
    Some(text)
}
