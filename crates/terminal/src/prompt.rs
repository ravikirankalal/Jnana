//! The prompt's first line: segments for the engine, user@db, the
//! transaction and Production, with the last run's timing on the right
//! (Terminal canvas, prompt line 1). Pure data: the view picks each tone's
//! colours from the theme.

use std::time::Duration;

use jnana_db::Engine;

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
}
