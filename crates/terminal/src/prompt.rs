//! What the prompt line says besides the client's own prompt: the
//! powerlevel10k-style right prompt (the last run's status, user@db, the
//! transaction, the timing) on the same line as the input. Pure data: the
//! view picks each tone's colours from the theme.

use std::time::Duration;

use jnana_db::Engine;

use crate::block::Mark;

/// How a segment is coloured.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    /// The engine: primary background.
    Primary,
    /// user@db: the muted background.
    Muted,
    /// No open transaction: success tint.
    Idle,
    /// An open transaction: warning.
    Txn,
    /// A failed transaction: danger.
    Failed,
    /// Production: danger tint.
    Production,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Segment {
    pub text: String,
    pub tone: Tone,
}

/// The transaction as the prompt shows it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TxnShown {
    #[default]
    Idle,
    Open { writes: usize },
    Failed,
}

/// "postgres 16", "mariadb 11.4", "oracle 23ai": the engine and the
/// version's leading numbers.
pub fn engine_label(engine: Engine, version: &str) -> String {
    let name = match engine {
        Engine::Postgres => "postgres",
        Engine::MySql if version.to_ascii_lowercase().contains("mariadb") => "mariadb",
        Engine::MySql => "mysql",
        Engine::Oracle => "oracle",
    };
    let short = short_version(engine, version);
    if short.is_empty() { name.to_string() } else { format!("{name} {short}") }
}

fn short_version(engine: Engine, version: &str) -> String {
    if engine == Engine::Oracle {
        // "Oracle Database 23ai Free Release …": the release name.
        return version
            .split_whitespace()
            .find(|w| w.chars().next().is_some_and(|c| c.is_ascii_digit()))
            .unwrap_or_default()
            .to_string();
    }
    let digits = version.split_whitespace().find(|w| w.chars().next().is_some_and(|c| c.is_ascii_digit())).unwrap_or_default();
    let parts: Vec<&str> = digits.split(|c: char| !c.is_ascii_digit()).filter(|p| !p.is_empty()).collect();
    match (engine, parts.as_slice()) {
        (Engine::Postgres, [major, ..]) => (*major).to_string(),
        (_, [major, minor, ..]) => format!("{major}.{minor}"),
        (_, [major]) => (*major).to_string(),
        _ => String::new(),
    }
}

pub fn segments(engine: &str, user: &str, database: &str, txn: TxnShown, production: bool) -> Vec<Segment> {
    let mut out = vec![
        Segment { text: engine.to_string(), tone: Tone::Primary },
        Segment { text: if database.is_empty() { user.to_string() } else { format!("{user}@{database}") }, tone: Tone::Muted },
        match txn {
            TxnShown::Idle => Segment { text: "idle".into(), tone: Tone::Idle },
            TxnShown::Open { writes } => {
                Segment { text: format!("txn · {writes} {}", if writes == 1 { "write" } else { "writes" }), tone: Tone::Txn }
            }
            TxnShown::Failed => Segment { text: "aborted".into(), tone: Tone::Failed },
        },
    ];
    if production {
        out.push(Segment { text: "Production".into(), tone: Tone::Production });
    }
    out
}

/// The right prompt, left to right: the last run's status ("✓", "✕",
/// "⊘ cancelled", or "running… Esc cancels" while one runs), user@db, the
/// transaction ("idle", "txn · 1 write", "aborted") and the last run's
/// timing. Shown muted at the right of the input line; it hides when the
/// input reaches it ([`right_prompt_fits`]).
pub fn right_prompt(user: &str, database: &str, txn: TxnShown, running: bool, last: Option<(Mark, Duration)>) -> Vec<Segment> {
    let mut out = Vec::new();
    match (running, last) {
        (true, _) => out.push(Segment { text: "running… Esc cancels".into(), tone: Tone::Muted }),
        (false, Some((mark, _))) => out.push(match mark {
            Mark::Error => Segment { text: "✕".into(), tone: Tone::Failed },
            Mark::Refused => Segment { text: "⊘ refused".into(), tone: Tone::Txn },
            Mark::Cancelled => Segment { text: "⊘ cancelled".into(), tone: Tone::Muted },
            _ => Segment { text: "✓".into(), tone: Tone::Idle },
        }),
        (false, None) => {}
    }
    let who = if database.is_empty() { user.to_string() } else { format!("{user}@{database}") };
    if !who.is_empty() {
        out.push(Segment { text: who, tone: Tone::Muted });
    }
    out.push(match txn {
        TxnShown::Idle => Segment { text: "idle".into(), tone: Tone::Muted },
        TxnShown::Open { writes } => Segment { text: format!("txn · {writes} {}", if writes == 1 { "write" } else { "writes" }), tone: Tone::Txn },
        TxnShown::Failed => Segment { text: "aborted".into(), tone: Tone::Failed },
    });
    if let (false, Some((_, d))) = (running, last) {
        out.push(Segment { text: duration(d), tone: Tone::Muted });
    }
    out
}

/// The gap between right-prompt segments, in characters.
pub const RIGHT_GAP: usize = 2;

/// Whether the right prompt still fits beside an input line of `used`
/// characters (prompt included) in `columns`: it hides once the input
/// reaches it, as powerlevel10k's does. `columns` 0 (not measured yet):
/// it shows.
pub fn right_prompt_fits(segments: &[Segment], used: usize, columns: usize) -> bool {
    let width: usize = segments.iter().map(|s| s.text.chars().count()).sum::<usize>() + RIGHT_GAP * segments.len().saturating_sub(1);
    columns == 0 || used + RIGHT_GAP + width <= columns
}

/// "6 ms", "1.2 s", "2 min 5 s".
pub fn duration(d: Duration) -> String {
    let ms = d.as_millis();
    if ms < 1000 {
        format!("{ms} ms")
    } else if ms < 60_000 {
        format!("{:.1} s", d.as_secs_f64())
    } else {
        format!("{} min {} s", ms / 60_000, (ms % 60_000) / 1000)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels() {
        assert_eq!(engine_label(Engine::Postgres, "PostgreSQL 16.15 on x86_64"), "postgres 16");
        assert_eq!(engine_label(Engine::MySql, "11.4.4-MariaDB"), "mariadb 11.4");
        assert_eq!(engine_label(Engine::Oracle, "Oracle Database 23ai Free"), "oracle 23ai");
        assert_eq!(duration(Duration::from_millis(6)), "6 ms");
        let s = segments("postgres 16", "nfs_ops", "nfs", TxnShown::Open { writes: 1 }, true);
        assert_eq!(s.iter().map(|s| s.text.as_str()).collect::<Vec<_>>(), ["postgres 16", "nfs_ops@nfs", "txn · 1 write", "Production"]);
    }

    #[test]
    fn the_right_prompt_has_status_who_txn_and_timing_and_hides_when_reached() {
        let texts = |s: &[Segment]| s.iter().map(|s| s.text.clone()).collect::<Vec<_>>();
        let done = right_prompt("NFS", "NFSPODIMPL", TxnShown::Idle, false, Some((Mark::Ok, Duration::from_millis(6))));
        assert_eq!(texts(&done), ["✓", "NFS@NFSPODIMPL", "idle", "6 ms"]);
        let running = right_prompt("nfs_ops", "nfs", TxnShown::Open { writes: 2 }, true, Some((Mark::Ok, Duration::from_millis(6))));
        assert_eq!(texts(&running), ["running… Esc cancels", "nfs_ops@nfs", "txn · 2 writes"]);
        assert_eq!(texts(&right_prompt("u", "", TxnShown::Failed, false, None)), ["u", "aborted"]);
        // "✓  NFS@NFSPODIMPL  idle  6 ms" is 29 characters wide.
        assert!(right_prompt_fits(&done, 5, 36));
        assert!(!right_prompt_fits(&done, 6, 36), "the input reached it");
        assert!(right_prompt_fits(&done, 500, 0), "not measured yet");
    }
}
