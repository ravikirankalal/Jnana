//! Oracle's dialect (moved from the `match engine` arms of `sql.rs`,
//! `safety.rs`, `gate.rs`, `session.rs` and `sql/table_query.rs`).

use std::ops::Range;

use crate::bind::Bind;
use crate::engine::{Dialect, LiteralStyle, common_literal, double_quoted, single_quoted};
use crate::gate::Guard;
use crate::safety::{ClassRules, SafetyCheck, StatementClass, classify_by, quote};
use crate::session::TxnStep;
use crate::sql::{self, LexRules, TxnEffect, is_binary_float_value, is_hex, is_iso_datetime_prefix, oracle_temporal};
use crate::{ConnectionProfile, Engine, Plan, ValueKind};

pub(crate) struct OraDialect;

pub(crate) static LEX: LexRules = LexRules {
    hash_comments: false,
    slash_blocks: true,
    q_quotes: true,
    backslash_escapes: false,
    backticks: false,
    dollar_quotes: false,
    colon_params: true,
    executable_comments: false,
    compound_blocks: false,
    nested_comments: false,
    dash_needs_space: false,
    cr_ends_comment: false,
    e_strings: false,
    atomic_bodies: false,
    ansi_quotes: false,
    executable_inline: false,
};

const CLASS: ClassRules = ClassRules { select_into_writes: false, begin_is_block: true };

/// Whether a statement starting `first second` is DDL, before and after
/// which Oracle commits: the list of its SQL Language Reference, "Types of
/// SQL Statements". Not `ALTER SESSION` or `ALTER SYSTEM`, which the same
/// page says don't commit.
fn commits_by_rule(first: &str, second: &str) -> bool {
    match first {
        "ALTER" => !matches!(second, "SESSION" | "SYSTEM"),
        "ANALYZE" | "ASSOCIATE" | "AUDIT" | "COMMENT" | "CREATE" | "DISASSOCIATE" | "DROP" | "FLASHBACK" | "GRANT" | "NOAUDIT" | "PURGE"
        | "RENAME" | "REVOKE" | "TRUNCATE" => true,
        _ => false,
    }
}

impl Dialect for OraDialect {
    fn engine(&self) -> Engine {
        Engine::Oracle
    }

    fn lex_rules(&self) -> &'static LexRules {
        &LEX
    }

    fn classify(&self, stmt: &str) -> StatementClass {
        match sql::leading_keywords(stmt, 1).first().map(String::as_str) {
            // DDL to Oracle, unknown to the shared rules.
            Some("ANALYZE" | "ASSOCIATE" | "DISASSOCIATE") => StatementClass::Ddl,
            _ => classify_by(stmt, &LEX, CLASS),
        }
    }

    /// Never autocommits: any DML opens a transaction; `COMMIT`, `ROLLBACK`
    /// or DDL (implicit commit) close it.
    fn txn_effect(&self, stmt: &str) -> TxnEffect {
        let (common, first, second) = sql::txn_effect_common(stmt);
        if let Some(e) = common {
            return e;
        }
        match first.as_str() {
            "INSERT" | "UPDATE" | "DELETE" | "MERGE" | "LOCK" => TxnEffect::Opens,
            _ if commits_by_rule(&first, &second) => TxnEffect::Closes,
            _ => TxnEffect::None,
        }
    }

    /// Any successful write opens a transaction (PL/SQL blocks, `CALL`,
    /// unknown statements), since nothing autocommits. No `AND CHAIN`.
    fn txn_step(&self, stmt: &str, _autocommit_off: bool) -> TxnStep {
        let step = TxnStep::explicit(stmt, self.txn_effect(stmt), false, false);
        if step != TxnStep::None {
            return step;
        }
        if self.classify(stmt) == StatementClass::Write { TxnStep::Opens } else { TxnStep::None }
    }

    /// `ALTER SYSTEM` changes the server at once and commits nothing.
    fn at_once_verb(&self, stmt: &str) -> Option<String> {
        let w = sql::leading_keywords(stmt, 2);
        (w.first().is_some_and(|w| w == "ALTER") && w.get(1).is_some_and(|w| w == "SYSTEM")).then(|| "ALTER SYSTEM".to_string())
    }

    fn implicit_commit(&self, stmt: &str) -> bool {
        let w = sql::leading_keywords(stmt, 2);
        let word = |i: usize| w.get(i).map(String::as_str).unwrap_or("");
        commits_by_rule(word(0), word(1))
    }

    /// ORA-02091 and ORA-02050: the COMMIT rolled the transaction back.
    fn failed_commit_rolled_back(&self, message: &str) -> bool {
        ["ORA-02091", "ORA-02050"].iter().any(|code| message.contains(code))
    }

    /// Deadlock (00060), the distributed commit's errors that don't say how
    /// it ended, and a materialized view refreshing on commit (12008, 12048).
    /// (ORA-02053 says committed; a stop, ORA-01013, rolls back no
    /// transaction.)
    fn commit_unproven(&self, message: &str) -> bool {
        ["ORA-00060", "ORA-02049", "ORA-02051", "ORA-02052", "ORA-02054", "ORA-12008", "ORA-12048"].iter().any(|code| message.contains(code))
    }

    /// `ALTER SESSION SET CURRENT_SCHEMA`.
    fn may_change_session_schema(&self, stmt: &str) -> bool {
        let w = sql::leading_keywords(stmt, 3);
        let word = |i: usize| w.get(i).map(String::as_str).unwrap_or("");
        word(0) == "ALTER" && word(1) == "SESSION" && stmt.to_lowercase().contains("current_schema")
    }

    /// Oracle opens transactions implicitly: nothing is wrapped.
    fn guard_statements(&self, _guard: Guard) -> (Option<&'static str>, Option<&'static str>) {
        (None, None)
    }

    fn quote_ident(&self, ident: &str) -> String {
        let upper_simple = ident.chars().next().is_some_and(|c| c.is_ascii_uppercase())
            && ident.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_' || c == '$' || c == '#')
            && !sql::is_keyword(ident)
            && !crate::reserved::is_reserved(Engine::Oracle, ident);
        if upper_simple { ident.to_string() } else { double_quoted(ident) }
    }

    fn quote_literal(&self, s: &str, _style: LiteralStyle) -> String {
        single_quoted(s, false)
    }

    /// Dates and timestamps as `DATE '…'`, `TO_DATE('…', …)` or `TIMESTAMP '…'`;
    /// hex RAW values as `HEXTORAW('…')`.
    fn literal(&self, type_name: &str, value: Option<&str>, style: LiteralStyle) -> String {
        if let Some(v) = value {
            if is_binary_float_value(type_name, v) {
                return binary_float_literal(&type_name.to_ascii_uppercase(), v.trim());
            }
            if let Some((_, fields)) = interval(type_name) {
                return format!("INTERVAL {} {fields}", self.quote_literal(v.trim(), style));
            }
            // '' is NULL to Oracle: an empty LOB is written as itself.
            if v.is_empty() && let Some(empty) = empty_lob(type_name) {
                return empty.into();
            }
            let base = base_name(type_name);
            if !v.is_empty() && matches!(base.as_str(), "NVARCHAR2" | "NCHAR" | "NCLOB") {
                return national(v, base == "NCLOB");
            }
            if v.len() > LITERAL_BYTES {
                // Too long for one literal: joined from pieces as a CLOB,
                // which these types are made from.
                let clob = || pieces(v, |piece| format!("TO_CLOB({})", self.quote_literal(piece, style)));
                match base.as_str() {
                    "CLOB" => return clob(),
                    "JSON" => return format!("JSON({})", clob()),
                    "XMLTYPE" | "SYS.XMLTYPE" => return format!("XMLTYPE({})", clob()),
                    "VECTOR" => return format!("TO_VECTOR({})", clob()),
                    _ => {}
                }
            }
            if let Some((moment, region)) = in_region(type_name, v) {
                return format!("FROM_TZ(TIMESTAMP {}, 'UTC') AT TIME ZONE '{region}'", self.quote_literal(moment, style));
            }
            match ValueKind::from_type_name(type_name) {
                ValueKind::Temporal => {
                    // The typed literals take no sign for a year before Christ.
                    if v.trim().starts_with('-') && let Some((function, format)) = temporal_format(type_name, v) {
                        return format!("{function}({}, '{format}')", self.quote_literal(&v.trim().replacen('T', " ", 1), style));
                    }
                    return oracle_temporal(&type_name.to_ascii_uppercase(), v.trim())
                        .unwrap_or_else(|| self.quote_literal(v, style));
                }
                ValueKind::Binary if is_hex(v) => return format!("HEXTORAW('{}')", v.trim()),
                _ => {}
            }
        }
        common_literal(self, type_name, value, style, "TRUE", "FALSE")
    }

    /// `:n`; dates and timestamps wrapped as `literal` writes them, by the
    /// value's shape (`TO_DATE(:n, …)`, `TO_TIMESTAMP(:n, …)`), RAW as `HEXTORAW(:n)`.
    fn placeholder(&self, n: usize, bind: &Bind) -> String {
        let p = format!(":{n}");
        let Some(v) = bind.value.as_deref() else { return p };
        // Sent as '', an empty LOB would be NULL.
        if v.is_empty() && let Some(empty) = empty_lob(&bind.type_name) {
            let as_lob = if empty == "EMPTY_BLOB()" { format!("TO_BLOB(HEXTORAW({p}))") } else { format!("TO_CLOB({p})") };
            return format!("NVL({as_lob}, {empty})");
        }
        if let Some((function, _)) = interval(&bind.type_name) {
            return format!("{function}({p})");
        }
        if let Some((_, region)) = in_region(&bind.type_name, v) {
            // The moment is the value's text before ` UTC`; the region, which
            // only its characters can name, is written into the statement.
            let moment = format!("TO_TIMESTAMP(RTRIM(REGEXP_SUBSTR({p}, '^[^U]+')), 'YYYY-MM-DD HH24:MI:SS.FF')");
            return format!("FROM_TZ({moment}, 'UTC') AT TIME ZONE '{region}'");
        }
        match bind.kind {
            ValueKind::Temporal => match temporal_format(&bind.type_name, v) {
                Some((func, fmt)) => format!("{func}({p}, '{fmt}')"),
                None => p,
            },
            // A BLOB's bytes are bound as bytes: as hex text for HEXTORAW,
            // over 32,767 characters of it were refused (ORA-01461).
            ValueKind::Binary if is_hex(v) && !bind.type_name.eq_ignore_ascii_case("BLOB") => format!("HEXTORAW({p})"),
            _ => p,
        }
    }

    /// Numbers bind as Oracle numbers, so a value must be one.
    fn check_bind(&self, b: &Bind) -> Result<(), crate::bind::BindError> {
        match b.value.as_deref() {
            Some(v) if b.kind == ValueKind::Number && !crate::sql::is_number(v) && !is_binary_float_value(&b.type_name, v) => {
                Err(crate::bind::BindError::NotANumber { column: b.column.clone(), value: v.to_string() })
            }
            _ => Ok(()),
        }
    }

    fn insert_defaults(&self, table: &str, first_column: &str) -> String {
        format!("INSERT INTO {table} ({first_column}) VALUES (DEFAULT)")
    }

    fn limit_clause(&self, limit: usize) -> String {
        format!(" FETCH FIRST {limit} ROWS ONLY")
    }

    fn page_clause(&self, offset: usize, count: usize) -> String {
        format!(" OFFSET {offset} ROWS FETCH NEXT {count} ROWS ONLY")
    }

    fn like_condition(&self, col: &str, pattern: &str, negate: bool, _text_column: bool) -> String {
        let not = if negate { "NOT " } else { "" };
        format!("UPPER({col}) {not}LIKE UPPER({pattern}) ESCAPE '!'")
    }

    fn bool_condition(&self, col: &str, value: bool) -> String {
        format!("{col} = {}", if value { "TRUE" } else { "FALSE" })
    }

    fn schema_switch_sql(&self, schema: &str, _search_path: Option<&str>) -> String {
        format!("ALTER SESSION SET CURRENT_SCHEMA = {}", self.quote_ident(schema))
    }

    fn current_schema_sql(&self) -> &'static str {
        "SELECT SYS_CONTEXT('USERENV', 'CURRENT_SCHEMA') FROM dual"
    }

    fn extra_keyword_ranges(&self, sql: &str) -> Vec<Range<usize>> {
        sql::clause_keyword_ranges(sql, &LEX, true)
    }

    /// No session-wide read-only or timeout: the statement check and a
    /// client-side cancel cover those. The profile's NLS settings.
    fn setup_statements(&self, p: &ConnectionProfile, _mariadb: bool) -> Vec<String> {
        let mut out = Vec::new();
        for (name, value) in &p.engine_settings.oracle.nls {
            let name = name.trim();
            if !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
                out.push(format!("ALTER SESSION SET {} = {}", name.to_ascii_uppercase(), quote(value)));
            }
        }
        if let Some(schema) = p.opens_in() {
            // Typed in lower case it means the folded name (sales → SALES);
            // mixed case is taken as written.
            let simple = schema.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '$' || c == '#');
            let name = if simple { schema.to_ascii_uppercase() } else { schema.to_string() };
            out.push(format!("ALTER SESSION SET CURRENT_SCHEMA = {}", self.quote_ident(&name)));
        }
        out
    }

    fn safety_checks(&self, _p: &ConnectionProfile, _version: &str) -> Vec<SafetyCheck> {
        Vec::new()
    }

    /// Oracle plans through `PLAN_TABLE` on the metadata session.
    fn explain_sql(&self, _stmt: &str, _analyze: bool, _mariadb: bool) -> Option<String> {
        None
    }

    fn parse_plan(&self, _raw: &str, _analyze: bool, _mariadb: bool) -> anyhow::Result<Plan> {
        anyhow::bail!("Oracle plans are read from PLAN_TABLE")
    }
}

/// For an INTERVAL column: the function a bound value goes through, and the
/// fields of its literal (with room for any precision).
fn interval(type_name: &str) -> Option<(&'static str, &'static str)> {
    let upper = type_name.to_ascii_uppercase();
    if upper.starts_with("INTERVAL YEAR") {
        Some(("TO_YMINTERVAL", "YEAR(9) TO MONTH"))
    } else if upper.starts_with("INTERVAL DAY") {
        Some(("TO_DSINTERVAL", "DAY(9) TO SECOND(9)"))
    } else {
        None
    }
}

/// A BINARY_FLOAT / BINARY_DOUBLE value as a literal: infinity and NaN by
/// their names; an exponent with the `f` / `d` suffix, since a NUMBER
/// literal stops at 1e126.
fn binary_float_literal(upper_type: &str, v: &str) -> String {
    let lower = v.to_ascii_lowercase();
    match lower.trim_start_matches(['-', '+']) {
        "nan" => format!("{upper_type}_NAN"),
        "inf" | "infinity" => format!("{}{upper_type}_INFINITY", if lower.starts_with('-') { "-" } else { "" }),
        _ if lower.contains('e') => format!("{v}{}", if upper_type == "BINARY_FLOAT" { "f" } else { "d" }),
        _ => v.to_string(),
    }
}

/// The conversion a bound date or timestamp needs, as [`oracle_temporal`]
/// chooses it by the value's shape: `(function, format)`.
fn temporal_format(type_name: &str, v: &str) -> Option<(&'static str, String)> {
    // Before Christ: the year has a sign, which `SYYYY` reads.
    if let Some(rest) = v.trim().strip_prefix('-') {
        return temporal_format(type_name, rest).map(|(function, format)| (function, format!("S{format}")));
    }
    let literal = oracle_temporal(&type_name.to_ascii_uppercase(), v.trim())?;
    let (function, format) = if literal.starts_with("DATE '") {
        ("TO_DATE", "YYYY-MM-DD")
    } else if literal.starts_with("TO_DATE(") {
        ("TO_DATE", "YYYY-MM-DD HH24:MI:SS")
    } else if v.trim().len() == 10 {
        ("TO_TIMESTAMP", "YYYY-MM-DD")
    } else {
        // A zoned value (`… +02:00`, `… Europe/Paris`) keeps its zone, as the
        // literal `TIMESTAMP '…'` does.
        let v = v.trim();
        let (time, zone) = v.get(19..).map_or(("", ""), |rest| match rest.find([' ', '+', '-']) {
            Some(i) => (&rest[..i], rest[i..].trim()),
            None => (rest, ""),
        });
        let fraction = time.starts_with('.');
        let offset = zone.len() == 6
            && zone.starts_with(['+', '-'])
            && zone.as_bytes()[3] == b':'
            && zone.chars().enumerate().all(|(i, c)| i == 0 || i == 3 || c.is_ascii_digit());
        match (fraction, zone.is_empty(), offset) {
            (true, true, _) => ("TO_TIMESTAMP", "YYYY-MM-DD HH24:MI:SS.FF"),
            (false, true, _) => ("TO_TIMESTAMP", "YYYY-MM-DD HH24:MI:SS"),
            (true, false, true) => ("TO_TIMESTAMP_TZ", "YYYY-MM-DD HH24:MI:SS.FF TZH:TZM"),
            (false, false, true) => ("TO_TIMESTAMP_TZ", "YYYY-MM-DD HH24:MI:SS TZH:TZM"),
            (true, false, false) => ("TO_TIMESTAMP_TZ", "YYYY-MM-DD HH24:MI:SS.FF TZR"),
            (false, false, false) => ("TO_TIMESTAMP_TZ", "YYYY-MM-DD HH24:MI:SS TZR"),
        }
    };
    Some((function, format.to_string()))
}

/// A zoned value as the grid shows one in a region, `{moment} UTC {region}`,
/// apart; `None` for any other value, and for a region that is no name.
fn in_region<'a>(type_name: &str, v: &'a str) -> Option<(&'a str, &'a str)> {
    if !type_name.to_ascii_uppercase().starts_with("TIMESTAMP") {
        return None;
    }
    let (moment, region) = v.trim().split_once(" UTC ")?;
    let named = !region.is_empty() && region.chars().all(|c| c.is_ascii_alphanumeric() || "_/+-".contains(c));
    (named && moment.is_ascii() && is_iso_datetime_prefix(moment.trim_start_matches('-'))).then_some((moment, region))
}

/// The most bytes one quoted literal holds (without extended string sizes).
const LITERAL_BYTES: usize = 4000;

/// The most UTF-16 units one literal of the national character set holds.
const NATIONAL_UNITS: usize = 2000;

/// A type's name without its size, in capitals.
fn base_name(type_name: &str) -> String {
    type_name.split('(').next().unwrap_or(type_name).trim().to_ascii_uppercase()
}

/// A value of the national character set, so that the database's own set,
/// which a plain or `N'…'` literal passes through, can't replace a letter:
/// `N'…'` for ASCII, else `UNISTR` with every other character as the UTF-16
/// units `\XXXX` names (and a backslash doubled). In pieces each within one
/// literal's limits, joined (`lob`: as NCLOBs).
fn national(v: &str, lob: bool) -> String {
    let mut parts = Vec::new();
    let (mut text, mut plain, mut bytes, mut units) = (String::new(), true, 0, 0);
    for c in v.chars() {
        let (size, wide) = match c {
            '\\' => (2, 1),
            // Written `\0026`, `\000D`, `\000A` in a script's `UNISTR`.
            '&' | '\r' | '\n' => (5, 1),
            c if c.is_ascii() => (1, 1),
            c => (5 * c.len_utf16(), c.len_utf16()),
        };
        if bytes + size > LITERAL_BYTES || units + wide > NATIONAL_UNITS {
            parts.push((std::mem::take(&mut text), plain));
            (plain, bytes, units) = (true, 0, 0);
        }
        plain &= c.is_ascii();
        (bytes, units) = (bytes + size, units + wide);
        text.push(c);
    }
    parts.push((text, plain));
    let many = parts.len() > 1;
    let written: Vec<String> = parts
        .into_iter()
        .map(|(part, plain)| {
            let literal = if plain { format!("N{}", single_quoted(&part, false)) } else { unistr(&part) };
            if lob && many { format!("TO_NCLOB({literal})") } else { literal }
        })
        .collect();
    written.join(" || ")
}

/// `UNISTR('…')` of `v`.
fn unistr(v: &str) -> String {
    let mut out = String::from("UNISTR('");
    for c in v.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\'' => out.push_str("''"),
            c if c.is_ascii() => out.push(c),
            c => {
                for unit in c.encode_utf16(&mut [0; 2]) {
                    out.push_str(&format!("\\{unit:04X}"));
                }
            }
        }
    }
    out.push_str("')");
    out
}

/// `v` cut into pieces one literal each can hold, between characters, each
/// written by `write` and joined: the LOB they make is the value.
fn pieces(mut v: &str, write: impl Fn(&str) -> String) -> String {
    let mut out = Vec::new();
    while !v.is_empty() {
        let mut end = v.len().min(LITERAL_BYTES);
        while !v.is_char_boundary(end) {
            end -= 1;
        }
        let (piece, rest) = v.split_at(end);
        out.push(write(piece));
        v = rest;
    }
    out.join(" || ")
}

/// What an empty value of a LOB column of type `type_name` is written as.
fn empty_lob(type_name: &str) -> Option<&'static str> {
    match type_name.to_ascii_uppercase().as_str() {
        "CLOB" | "NCLOB" => Some("EMPTY_CLOB()"),
        "BLOB" => Some("EMPTY_BLOB()"),
        _ => None,
    }
}

/// The value an Oracle bind sends for `v` (see the driver): what a date
/// wrapper expects (the `T` of ISO times is a space; a DATE takes seconds only).
pub(crate) fn bound_text(b: &Bind, v: &str) -> String {
    // A zoned value by its region is sent as it is: its `UTC` has a `T`.
    if b.kind == ValueKind::Temporal && in_region(&b.type_name, v).is_none() {
        let v = v.trim().replacen('T', " ", 1);
        // A year before Christ has a sign: one character more.
        let to_seconds = if v.starts_with('-') { 20 } else { 19 };
        if b.type_name.to_ascii_uppercase().starts_with("DATE")
            && let Some(seconds) = v.get(..to_seconds)
            && v.len() > to_seconds
        {
            // A non-ASCII cut point keeps the whole text: Oracle rejects it.
            return seconds.to_string();
        }
        return v;
    }
    match b.kind {
        ValueKind::Number | ValueKind::Binary => v.trim().to_string(),
        _ => v.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zoned_timestamps_keep_their_zone() {
        let b = |v: &str| Bind::new("TS", "TIMESTAMP(6) WITH TIME ZONE", Some(v.into()));
        let ph = |v: &str| OraDialect.placeholder(1, &b(v));
        assert_eq!(ph("2026-11-30 09:26:56.66 +02:00"), "TO_TIMESTAMP_TZ(:1, 'YYYY-MM-DD HH24:MI:SS.FF TZH:TZM')");
        assert_eq!(ph("2026-11-30 09:26:56 -05:00"), "TO_TIMESTAMP_TZ(:1, 'YYYY-MM-DD HH24:MI:SS TZH:TZM')");
        assert_eq!(ph("2026-11-30 09:26:56 Europe/Paris"), "TO_TIMESTAMP_TZ(:1, 'YYYY-MM-DD HH24:MI:SS TZR')");
        assert_eq!(ph("2026-11-30 09:26:56.5"), "TO_TIMESTAMP(:1, 'YYYY-MM-DD HH24:MI:SS.FF')");
    }

    #[test]
    fn what_oracle_documents_as_ddl_commits_and_nothing_else_does() {
        for ddl in [
            "ALTER TABLE t ADD c int",
            "ANALYZE TABLE t VALIDATE STRUCTURE",
            "ASSOCIATE STATISTICS WITH COLUMNS t.c USING s",
            "AUDIT SELECT ON t",
            "COMMENT ON TABLE t IS 'x'",
            "DISASSOCIATE STATISTICS FROM TYPES o",
            "FLASHBACK TABLE t TO BEFORE DROP",
            "FLASHBACK DATABASE TO SCN 1",
            "NOAUDIT SELECT ON t",
            "PURGE RECYCLEBIN",
            "RENAME a TO b",
            "REVOKE SELECT ON t FROM u",
            "TRUNCATE TABLE t",
        ] {
            assert!(crate::safety::implicit_commit(ddl, Engine::Oracle), "{ddl}");
            assert_eq!(crate::sql::txn_effect(ddl, Engine::Oracle), TxnEffect::Closes, "{ddl}");
            assert_eq!(crate::safety::classify(ddl, Engine::Oracle), StatementClass::Ddl, "{ddl}");
        }
        for other in ["ALTER SESSION SET nls_date_format = 'x'", "ALTER SYSTEM FLUSH SHARED_POOL", "SET ROLE r", "UPDATE t SET a = 1", "SELECT 1 FROM dual"] {
            assert!(!crate::safety::implicit_commit(other, Engine::Oracle), "{other}");
            assert_ne!(crate::sql::txn_effect(other, Engine::Oracle), TxnEffect::Closes, "{other}");
        }
    }

    #[test]
    fn a_date_cut_never_splits_a_character() {
        let b = Bind::new("D", "DATE", Some("2026-01-01 00:00:0é".into()));
        assert_eq!(bound_text(&b, "2026-01-01 00:00:0é"), "2026-01-01 00:00:0é");
        let b = Bind::new("D", "DATE", Some("2026-01-01 00:00:00.123".into()));
        assert_eq!(bound_text(&b, "2026-01-01 00:00:00.123"), "2026-01-01 00:00:00");
    }
}
