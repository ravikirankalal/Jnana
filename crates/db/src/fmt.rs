//! Human-readable formatting of timings, counts and sizes for the UI.

use std::time::Duration;

/// Elapsed time with about three significant digits: `"0.42 ms"`, `"12.4 ms"`,
/// `"184 ms"`, `"1.82 s"`, `"12.3 s"`, `"2 min 05 s"`.
pub fn duration(d: Duration) -> String {
    let ms = d.as_secs_f64() * 1000.0;
    if ms < 10.0 {
        format!("{ms:.2} ms")
    } else if ms < 100.0 {
        format!("{ms:.1} ms")
    } else if ms < 999.5 {
        format!("{ms:.0} ms")
    } else if ms < 9_995.0 {
        format!("{:.2} s", ms / 1000.0)
    } else if ms < 59_950.0 {
        format!("{:.1} s", ms / 1000.0)
    } else {
        let secs = d.as_secs();
        if secs < 3600 {
            format!("{} min {:02} s", secs / 60, secs % 60)
        } else {
            format!("{} h {:02} min", secs / 3600, (secs % 3600) / 60)
        }
    }
}

/// Exact count with thousands separators: `"200,000"`.
pub fn count(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// `one` as it goes after `n`: "row" after 1, "rows" after any other count.
pub fn noun(n: u64, one: &str) -> String {
    if n == 1 { one.into() } else { format!("{one}s") }
}

/// A count and what it counts: `"1 row"`, `"1,204 rows"`.
pub fn counted(n: u64, one: &str) -> String {
    format!("{} {}", count(n), noun(n, one))
}

/// Storage size in binary units, labelled like `pg_size_pretty`: `"512 B"`,
/// `"8.00 KB"`, `"14.2 MB"`, `"1.05 GB"`. Negative sizes render as `"—"`.
pub fn bytes(n: i64) -> String {
    if n < 0 {
        return "—".into();
    }
    const UNITS: [&str; 6] = ["B", "KB", "MB", "GB", "TB", "PB"];
    if n < 1024 {
        return format!("{n} B");
    }
    let mut v = n as f64;
    let mut unit = 0;
    while v >= 1024.0 && unit < UNITS.len() - 1 {
        v /= 1024.0;
        unit += 1;
    }
    if v < 10.0 {
        format!("{v:.2} {}", UNITS[unit])
    } else if v < 100.0 {
        format!("{v:.1} {}", UNITS[unit])
    } else {
        format!("{v:.0} {}", UNITS[unit])
    }
}

/// Approximate row count from planner statistics: `"≈ 950"`, `"≈ 4.2k"`,
/// `"≈ 50k"`, `"≈ 1.3M"`, `"≈ 2.1B"`. Zero renders as `"0"`, negative
/// (unknown) as `"—"`.
pub fn estimate(n: i64) -> String {
    if n < 0 {
        return "—".into();
    }
    if n == 0 {
        // Statistics say empty; show it plainly rather than as an estimate.
        return "0".into();
    }
    let v = n as f64;
    let short = |v: f64, suffix: &str| {
        if v < 9.95 { format!("{v:.1}{suffix}") } else { format!("{v:.0}{suffix}") }
    };
    let s = if n < 1_000 {
        n.to_string()
    } else if n < 999_500 {
        short(v / 1e3, "k")
    } else if n < 999_500_000 {
        short(v / 1e6, "M")
    } else {
        short(v / 1e9, "B")
    };
    format!("≈ {s}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn durations() {
        assert_eq!(duration(Duration::from_micros(420)), "0.42 ms");
        assert_eq!(duration(Duration::from_micros(12_400)), "12.4 ms");
        assert_eq!(duration(Duration::from_micros(184_200)), "184 ms");
        assert_eq!(duration(Duration::from_millis(1_820)), "1.82 s");
        assert_eq!(duration(Duration::from_millis(12_340)), "12.3 s");
        assert_eq!(duration(Duration::from_secs(125)), "2 min 05 s");
        assert_eq!(duration(Duration::from_secs(3_700)), "1 h 01 min");
    }

    #[test]
    fn counts() {
        assert_eq!(count(0), "0");
        assert_eq!(count(999), "999");
        assert_eq!(count(1_000), "1,000");
        assert_eq!(count(200_000), "200,000");
        assert_eq!(count(12_345_678), "12,345,678");
    }

    #[test]
    fn one_thing_is_counted_in_the_singular() {
        assert_eq!(counted(1, "row"), "1 row");
        assert_eq!(counted(0, "column"), "0 columns");
        assert_eq!(counted(1_204, "connection"), "1,204 connections");
    }

    #[test]
    fn sizes() {
        assert_eq!(bytes(512), "512 B");
        assert_eq!(bytes(8192), "8.00 KB");
        assert_eq!(bytes(14_890_000), "14.2 MB");
        assert_eq!(bytes(-1), "—");
    }

    #[test]
    fn estimates() {
        assert_eq!(estimate(0), "0");
        assert_eq!(estimate(-1), "—");
        assert_eq!(estimate(950), "≈ 950");
        assert_eq!(estimate(4_200), "≈ 4.2k");
        assert_eq!(estimate(50_123), "≈ 50k");
        assert_eq!(estimate(1_300_000), "≈ 1.3M");
        assert_eq!(estimate(999_999), "≈ 1.0M");
    }
}
