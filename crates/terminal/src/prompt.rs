//! The terminal's own prompt (canvas 6.14, variant D): joined tinted pills
//! (the dialect, user@db, the transaction, Production) and then one `❯`,
//! the same on every engine. Who and where give way to the input as the
//! tab narrows ([`collapse_level`]); the engine and its version stay. Pure data: the view picks each tone's
//! colours from the theme. Files keep the client's own prompt.

use std::time::Duration;

use jnana_db::Engine;
use serde::{Deserialize, Serialize};

/// The cursor's mark, U+276F (JetBrains Mono has it).
pub const CURSOR: &str = "❯";

/// How a pill is coloured.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    /// The dialect: primary.
    Primary,
    /// user@db: muted.
    Muted,
    /// An open transaction: warning.
    Txn,
    /// An aborted transaction (Postgres): danger.
    Failed,
    /// Production: danger.
    Production,
}

/// What a pill shows, for its icon.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PillKind {
    Engine,
    Who,
    Txn,
    Production,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pill {
    pub kind: PillKind,
    /// Empty when the pill is down to its icon.
    pub text: String,
    pub tone: Tone,
    pub icon: bool,
}

/// The transaction as the prompt shows it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum TxnShown {
    #[default]
    Idle,
    Open {
        writes: usize,
        /// The server holds writes the parser couldn't count (phase 14n):
        /// "writes not counted" instead of the number. Saved blocks from
        /// before 14n read as counted.
        #[serde(default)]
        uncounted: bool,
    },
    Failed,
}

impl TxnShown {
    pub fn is_idle(self) -> bool {
        self == TxnShown::Idle
    }
}

/// Where a prompt stands: what the pills say.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Where {
    pub engine: Option<Engine>,
    /// The server's version string ("PostgreSQL 16.4 on …", "11.4.4-MariaDB").
    pub version: String,
    pub user: String,
    pub database: String,
    /// The schema when it isn't the default one ([`shown_schema`]).
    pub schema: Option<String>,
    pub txn: TxnShown,
    pub production: bool,
}

/// How far the pills have collapsed: 0 all, 1 the database alone (no
/// user), 2 who and where as an icon. The engine and its version, the
/// transaction and Production keep their text, and `❯` always shows (the
/// owner, 5 Dec: the version never collapses on the live line).
pub const MAX_LEVEL: u8 = 2;

/// The dialect's short name ("pg", "maria", "mysql", "ora").
pub fn dialect(engine: Engine, version: &str) -> &'static str {
    match engine {
        Engine::Postgres => "pg",
        Engine::MySql if version.to_ascii_lowercase().contains("mariadb") => "maria",
        Engine::MySql => "mysql",
        Engine::Oracle => "ora",
    }
}

/// "pg 16", "maria 11.4", "ora 23ai": the dialect and the version's
/// leading numbers.
pub fn dialect_label(engine: Engine, version: &str) -> String {
    let name = dialect(engine, version);
    let short = short_version(engine, version);
    if short.is_empty() { name.to_string() } else { format!("{name} {short}") }
}

fn short_version(engine: Engine, version: &str) -> String {
    let digits = version.split_whitespace().find(|w| w.chars().next().is_some_and(|c| c.is_ascii_digit())).unwrap_or_default();
    let parts: Vec<&str> = digits.split(|c: char| !c.is_ascii_digit()).filter(|p| !p.is_empty()).collect();
    if engine == Engine::Oracle {
        // "23.0.0.0.0" or "Oracle Database 23ai Free …": the release's
        // marketing name.
        let suffix = match parts.first().copied() {
            Some("23") => Some("ai"),
            Some("21" | "19" | "18" | "12") => Some("c"),
            Some("11") => Some("g"),
            _ => None,
        };
        return match (suffix, parts.as_slice()) {
            (Some(s), [major, ..]) => format!("{major}{s}"),
            (None, [major, minor, ..]) => format!("{major}.{minor}"),
            (None, [major]) => (*major).to_string(),
            _ => String::new(),
        };
    }
    match (engine, parts.as_slice()) {
        (Engine::Postgres, [major, ..]) => (*major).to_string(),
        (_, [major, minor, ..]) => format!("{major}.{minor}"),
        (_, [major]) => (*major).to_string(),
        _ => String::new(),
    }
}

/// The user without MySQL's host part (`CURRENT_USER()` is `jnana@%`).
pub fn user_name(user: &str) -> &str {
    user.split_once('@').map_or(user, |(name, _)| name)
}

/// The schema to show after the database: Postgres when it isn't
/// `public`, Oracle when it isn't the user's own; never on MariaDB/MySQL.
pub fn shown_schema(engine: Engine, user: &str, schema: &str) -> Option<String> {
    let schema = schema.trim();
    let shown = match engine {
        Engine::Postgres => !schema.is_empty() && schema != "public",
        Engine::Oracle => !schema.is_empty() && !schema.eq_ignore_ascii_case(user),
        Engine::MySql => false,
    };
    shown.then(|| schema.to_string())
}

/// The pills at collapse `level`, left to right.
pub fn pills(w: &Where, level: u8) -> Vec<Pill> {
    let mut out = Vec::new();
    if let Some(engine) = w.engine {
        out.push(Pill { kind: PillKind::Engine, text: dialect_label(engine, &w.version), tone: Tone::Primary, icon: true });
    }
    let db = match &w.schema {
        Some(s) if !w.database.is_empty() => format!("{}/{s}", w.database),
        Some(s) => s.clone(),
        None => w.database.clone(),
    };
    let who = match level {
        0 if w.user.is_empty() => db,
        0 if db.is_empty() => w.user.clone(),
        0 => format!("{}@{db}", w.user),
        1 => if db.is_empty() { w.user.clone() } else { db },
        _ => String::new(),
    };
    if !who.is_empty() || level >= MAX_LEVEL {
        // Down to icons, the user's icon stands for who and where.
        out.push(Pill { kind: PillKind::Who, icon: who.is_empty(), text: who, tone: Tone::Muted });
    }
    match w.txn {
        TxnShown::Idle => {}
        TxnShown::Open { uncounted: true, .. } => out.push(Pill { kind: PillKind::Txn, text: format!("txn · {NOT_COUNTED}"), tone: Tone::Txn, icon: true }),
        TxnShown::Open { writes: 0, .. } => out.push(Pill { kind: PillKind::Txn, text: "txn".into(), tone: Tone::Txn, icon: true }),
        TxnShown::Open { writes, .. } => out.push(Pill { kind: PillKind::Txn, text: format!("txn {writes}"), tone: Tone::Txn, icon: true }),
        TxnShown::Failed => out.push(Pill { kind: PillKind::Txn, text: "aborted".into(), tone: Tone::Failed, icon: true }),
    }
    if w.production {
        out.push(Pill { kind: PillKind::Production, text: "prod".into(), tone: Tone::Production, icon: false });
    }
    out
}

/// The pills' width in characters: each pill's text, its icon (two) and
/// its padding (two with text, one without).
pub fn width(pills: &[Pill]) -> usize {
    pills.iter().map(|p| p.text.chars().count() + if p.icon { 2 } else { 0 } + if p.text.is_empty() { 1 } else { 2 }).sum()
}

/// The first level at which the pills take at most a third of `columns`
/// (the input line's width in characters; 0, not measured yet: all).
pub fn collapse_level(w: &Where, columns: usize) -> u8 {
    if columns == 0 {
        return 0;
    }
    (0..MAX_LEVEL).find(|&level| width(&pills(w, level)) * 3 <= columns).unwrap_or(MAX_LEVEL)
}

/// "6 ms", "1.2 s", "2 min 5 s".
pub fn duration(d: Duration) -> String {
    let ms = d.as_millis();
    // Tenths of a second, rounded as `{:.1}` would; 59.95 s and up is a minute.
    let tenths = (ms + 50) / 100;
    if ms < 1000 {
        format!("{ms} ms")
    } else if tenths < 600 {
        format!("{}.{} s", tenths / 10, tenths % 10)
    } else {
        let s = (ms + 500) / 1000;
        format!("{} min {} s", s / 60, s % 60)
    }
}

/// What a transaction's writes are called when the server holds some the
/// parser couldn't count (phase 14n), in place of a number.
pub const NOT_COUNTED: &str = "writes not counted";

/// "3 writes", "1 write", or "writes not counted" (phase 14n).
pub fn writes_text(writes: usize, uncounted: bool) -> String {
    if uncounted {
        NOT_COUNTED.to_string()
    } else {
        format!("{writes} {}", if writes == 1 { "write" } else { "writes" })
    }
}

/// The Commit bar's line: "UPDATE changed 3 rows in Local Postgres.", or
/// "1 transaction open in Local Postgres · writes not counted." when the
/// server holds writes the parser couldn't count (phase 14n).
pub fn commit_gate_text(verb: &str, rows: u64, uncounted: bool, at: &str) -> String {
    if uncounted {
        format!("1 transaction open in {at} · {NOT_COUNTED}.")
    } else {
        format!("{verb} changed {rows} {} in {at}.", if rows == 1 { "row" } else { "rows" })
    }
}

/// The Commit bar's title (phase 19, a standing summary, not a question):
/// "Open transaction · 2 writes · 3 rows · uncommitted".
pub fn open_txn_text(writes: usize, uncounted: bool, rows: u64) -> String {
    let rows = if uncounted { String::new() } else { format!(" · {rows} {}", if rows == 1 { "row" } else { "rows" }) };
    format!("Open transaction · {}{rows} · uncommitted", writes_text(writes, uncounted))
}

/// The Commit bar's waiting line while an agent's write waits on your
/// transaction (phase 19): "RaviBot is waiting for your Commit or Roll back
/// · Hold late orders".
pub fn held_write_text(agent: &str, title: &str, failed: bool) -> String {
    format!("{} · {title}", commit_wait_text(agent, failed))
}

/// The Commit bar's waiting line while an agent waits on the transaction
/// (14a, canvas CommitWait): "Claude Code is waiting for your Commit or
/// Roll back"; on a failed transaction only Roll back is left.
pub fn commit_wait_text(agent: &str, failed: bool) -> String {
    if failed { format!("{agent} is waiting for your Roll back") } else { format!("{agent} is waiting for your Commit or Roll back") }
}

/// "In transaction · 3 writes · open 1 min 48 s" for the status header;
/// "In transaction · writes not counted · open 40 s" when uncounted.
pub fn txn_header(writes: usize, uncounted: bool, open: Duration) -> String {
    let open = if open.as_secs() < 60 { format!("{} s", open.as_secs()) } else { format!("{} min {} s", open.as_secs() / 60, open.as_secs() % 60) };
    format!("In transaction · {} · open {open}", writes_text(writes, uncounted))
}

/// "running 12.4 s" while a statement runs.
pub fn running(elapsed: Duration) -> String {
    format!("running {}", clock(elapsed))
}

/// The running clock (ST22, ER5): it ticks every 100 ms with one decimal,
/// "0.3 s", "12.4 s", then "1 min 04 s" (seconds two digits, so it doesn't
/// jump); tenths are cut, never rounded up, so it never reads ahead.
pub fn clock(elapsed: Duration) -> String {
    let tenths = elapsed.as_millis() / 100;
    if tenths < 600 {
        format!("{}.{} s", tenths / 10, tenths % 10)
    } else {
        let s = tenths / 10;
        format!("{} min {:02} s", s / 60, s % 60)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(engine: Engine, version: &str, user: &str, db: &str) -> Where {
        Where { engine: Some(engine), version: version.into(), user: user.into(), database: db.into(), ..Default::default() }
    }

    fn texts(p: &[Pill]) -> Vec<String> {
        p.iter().map(|p| p.text.clone()).collect()
    }

    #[test]
    fn dialects() {
        assert_eq!(dialect_label(Engine::Postgres, "PostgreSQL 16.15 on x86_64"), "pg 16");
        assert_eq!(dialect_label(Engine::MySql, "11.4.4-MariaDB"), "maria 11.4");
        assert_eq!(dialect_label(Engine::MySql, "8.0.36"), "mysql 8.0");
        assert_eq!(dialect_label(Engine::Oracle, "Oracle Database 23ai Free"), "ora 23ai");
        assert_eq!(dialect_label(Engine::Oracle, "23.0.0.0.0"), "ora 23ai");
        assert_eq!(dialect_label(Engine::Oracle, "19.3.0.0.0"), "ora 19c");
        assert_eq!(dialect_label(Engine::Oracle, "11.2.0.4.0"), "ora 11g");
        assert_eq!(dialect_label(Engine::Oracle, "10.2.0.1"), "ora 10.2");
        assert_eq!(user_name("jnana@%"), "jnana");
        assert_eq!(user_name("JNANA"), "JNANA");
        assert_eq!(duration(Duration::from_millis(6)), "6 ms");
    }

    #[test]
    fn pills_say_dialect_who_txn_and_production() {
        let mut w = at(Engine::Postgres, "PostgreSQL 16.4", "postgres", "shop");
        assert_eq!(texts(&pills(&w, 0)), ["pg 16", "postgres@shop"]);
        w.txn = TxnShown::Open { writes: 0, uncounted: false };
        assert_eq!(texts(&pills(&w, 0)), ["pg 16", "postgres@shop", "txn"]);
        w.txn = TxnShown::Open { writes: 3, uncounted: false };
        w.production = true;
        assert_eq!(texts(&pills(&w, 0)), ["pg 16", "postgres@shop", "txn 3", "prod"]);
        w.txn = TxnShown::Open { writes: 0, uncounted: true };
        assert_eq!(texts(&pills(&w, 0)), ["pg 16", "postgres@shop", "txn · writes not counted", "prod"]);
        w.txn = TxnShown::Failed;
        assert_eq!(pills(&w, 0)[2].tone, Tone::Failed);
        let o = at(Engine::Oracle, "Oracle Database 23ai Free", "JNANA", "FREEPDB1");
        assert_eq!(texts(&pills(&o, 0)), ["ora 23ai", "JNANA@FREEPDB1"]);
    }

    #[test]
    fn a_schema_shows_only_when_it_is_not_the_default() {
        assert_eq!(shown_schema(Engine::Postgres, "shop_app", "sales").as_deref(), Some("sales"));
        assert_eq!(shown_schema(Engine::Postgres, "shop_app", "public"), None);
        assert_eq!(shown_schema(Engine::Oracle, "JNANA", "jnana"), None);
        assert_eq!(shown_schema(Engine::Oracle, "JNANA", "HR").as_deref(), Some("HR"));
        assert_eq!(shown_schema(Engine::MySql, "jnana", "shop"), None);
        let mut w = at(Engine::Postgres, "PostgreSQL 16.4", "shop_app", "shop");
        w.schema = Some("sales".into());
        assert_eq!(texts(&pills(&w, 0))[1], "shop_app@shop/sales");
        assert_eq!(texts(&pills(&w, 1))[1], "shop/sales");
    }

    #[test]
    fn pills_collapse_user_then_to_an_icon_and_never_the_version_or_txn() {
        let mut w = at(Engine::Postgres, "PostgreSQL 16.4", "postgres", "shop");
        w.txn = TxnShown::Open { writes: 2, uncounted: false };
        w.production = true;
        assert_eq!(texts(&pills(&w, 1)), ["pg 16", "shop", "txn 2", "prod"]);
        let icons = pills(&w, 2);
        assert_eq!(texts(&icons), ["pg 16", "", "txn 2", "prod"]);
        assert!(icons[1].icon);
        // "pg 16" (2+5+2) + "postgres@shop" (13+2) + "txn 2" (2+5+2) + "prod" (4+2) = 39.
        assert_eq!(width(&pills(&w, 0)), 39);
        assert_eq!(collapse_level(&w, 117), 0);
        assert_eq!(collapse_level(&w, 116), 1);
        assert_eq!(collapse_level(&w, 10), MAX_LEVEL);
        assert_eq!(collapse_level(&w, 0), 0, "not measured yet");
    }

    #[test]
    fn a_new_pill_never_brings_back_a_collapsed_one() {
        let o = at(Engine::Oracle, "Oracle 23.0.0.0.0", "JNANA", "FREEPDB1");
        let mut txn = o.clone();
        txn.txn = TxnShown::Open { writes: 1, uncounted: false };
        for columns in 0..200 {
            assert!(collapse_level(&txn, columns) >= collapse_level(&o, columns), "{columns} columns");
            assert_eq!(pills(&o, collapse_level(&o, columns))[0].text, "ora 23ai");
        }
    }

    #[test]
    fn header_and_running_text() {
        assert_eq!(txn_header(3, false, Duration::from_secs(108)), "In transaction · 3 writes · open 1 min 48 s");
        assert_eq!(txn_header(1, false, Duration::from_secs(40)), "In transaction · 1 write · open 40 s");
        assert_eq!(txn_header(0, true, Duration::from_secs(40)), "In transaction · writes not counted · open 40 s");
        assert_eq!(commit_wait_text("Claude Code", false), "Claude Code is waiting for your Commit or Roll back");
        assert_eq!(held_write_text("RaviBot", "Hold late orders", false), "RaviBot is waiting for your Commit or Roll back · Hold late orders");
        assert_eq!(open_txn_text(2, false, 3), "Open transaction · 2 writes · 3 rows · uncommitted");
        assert_eq!(open_txn_text(1, false, 1), "Open transaction · 1 write · 1 row · uncommitted");
        assert_eq!(commit_wait_text("Claude Code", true), "Claude Code is waiting for your Roll back");
        assert_eq!(writes_text(1, false), "1 write");
        assert_eq!(writes_text(0, true), "writes not counted");
        assert_eq!(commit_gate_text("UPDATE", 3, false, "Local Postgres"), "UPDATE changed 3 rows in Local Postgres.");
        assert_eq!(commit_gate_text("UPDATE", 1, false, "Local Postgres"), "UPDATE changed 1 row in Local Postgres.");
        assert_eq!(commit_gate_text("The transaction", 0, true, "Oracle Free"), "1 transaction open in Oracle Free · writes not counted.");
        assert_eq!(txn_header(2, true, Duration::from_secs(40)), "In transaction · writes not counted · open 40 s", "the server holds more than the 2 counted");
        assert_eq!(running(Duration::from_millis(12_400)), "running 12.4 s");
    }

    #[test]
    fn durations_never_say_sixty_seconds() {
        assert_eq!(duration(Duration::from_millis(6)), "6 ms");
        assert_eq!(duration(Duration::from_millis(999)), "999 ms");
        assert_eq!(duration(Duration::from_millis(1_000)), "1.0 s");
        assert_eq!(duration(Duration::from_millis(1_249)), "1.2 s");
        assert_eq!(duration(Duration::from_millis(59_940)), "59.9 s");
        // Rounding up to 60.0 s would read wrong: it is a minute.
        assert_eq!(duration(Duration::from_millis(59_960)), "1 min 0 s");
        assert_eq!(duration(Duration::from_millis(125_000)), "2 min 5 s");
    }

    #[test]
    fn the_running_clock_has_one_decimal_then_minutes() {
        assert_eq!(clock(Duration::from_millis(40)), "0.0 s");
        assert_eq!(clock(Duration::from_millis(3_250)), "3.2 s");
        assert_eq!(clock(Duration::from_millis(59_990)), "59.9 s", "never ahead of itself");
        assert_eq!(clock(Duration::from_millis(64_000)), "1 min 04 s");
        assert_eq!(clock(Duration::from_millis(600_500)), "10 min 00 s");
        assert_eq!(running(Duration::from_millis(3_200)), "running 3.2 s");
    }
}
