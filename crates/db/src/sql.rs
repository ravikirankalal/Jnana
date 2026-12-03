//! A small, allocation-light SQL lexer shared by the editor (syntax highlighting)
//! and the executor (statement splitting). It understands the quoting rules of
//! all three dialects: PostgreSQL dollar quotes, MySQL backticks, Oracle `q'[...]'`
//! literals and `/`-terminated PL/SQL blocks.

use super::Engine;

mod edits;
mod table_query;

pub use edits::{RowChange, edit_order, edit_script, edit_statement, edit_statements};
pub use table_query::{
    DEFAULT_TABLE_LIMIT, Filter, FilterKind, FilterOp, LIMIT_CHOICES, TableQuery, TableRef, check_value, condition,
    is_number, literal, table_count_query, table_query, table_query_page, where_clause,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TokenKind {
    Whitespace,
    Comment,
    String,
    QuotedIdent,
    Number,
    Keyword,
    Function,
    Type,
    Ident,
    Operator,
    Param,
    Semicolon,
    /// Oracle SQL*Plus-style terminator: a line holding only `/`.
    SlashLine,
    Punct,
}

#[derive(Debug, Clone, Copy)]
pub struct Token {
    pub kind: TokenKind,
    pub start: usize,
    pub end: usize,
}

const KEYWORDS: &[&str] = &[
    "ADD", "ALL", "ALTER", "ANALYZE", "AND", "ANY", "AS", "ASC", "BEGIN", "BETWEEN", "BY", "CASCADE",
    "CASE", "CHECK", "COLUMN", "COMMIT", "CONSTRAINT", "CREATE", "CROSS", "CURRENT_DATE",
    "CURRENT_TIMESTAMP", "DATABASE", "DECLARE", "DEFAULT", "DELETE", "DESC", "DESCRIBE", "DISTINCT",
    "DO", "DROP", "ELSE", "END", "EXCEPT", "EXISTS", "EXPLAIN", "FALSE", "FETCH", "FILTER", "FIRST",
    "FOR", "FOREIGN", "FROM", "FULL", "FUNCTION", "GRANT", "GROUP", "HAVING", "IF", "ILIKE", "IN",
    "INDEX", "INNER", "INSERT", "INTERSECT", "INTO", "IS", "JOIN", "KEY", "LATERAL", "LEFT", "LIKE",
    "LIMIT", "MERGE", "MINUS", "NATURAL", "NEXT", "NOT", "NULL", "NULLS", "OFFSET", "ON", "ONLY", "OR",
    "ORDER", "OUTER", "OVER", "PARTITION", "PRIMARY", "PROCEDURE", "REFERENCES", "REPLACE",
    "RETURNING", "REVOKE", "RIGHT", "ROLLBACK", "ROW", "ROWS", "SAVEPOINT", "SCHEMA", "SELECT", "SET",
    "SHOW", "START", "TABLE", "THEN", "TO", "TRANSACTION", "TRIGGER", "TRUE", "TRUNCATE", "UNION",
    "UNIQUE", "UPDATE", "USE", "USING", "VALUES", "VIEW", "WHEN", "WHERE", "WINDOW", "WITH",
    "RECURSIVE", "MATERIALIZED", "CONFLICT", "NOTHING", "EXCLUDED", "DUAL", "CONNECT", "PRIOR",
    "LEVEL", "SYSDATE", "SYSTIMESTAMP", "ROWNUM", "LOOP", "EXCEPTION", "RETURN", "RETURNS", "LANGUAGE",
    "VACUUM", "INTERVAL", "ASC", "AUTO_INCREMENT", "ENGINE", "IDENTITY", "GENERATED", "ALWAYS",
];

const FUNCTIONS: &[&str] = &[
    "AVG", "COALESCE", "CONCAT", "COUNT", "DATE_TRUNC", "DECODE", "EXTRACT", "GREATEST", "IFNULL",
    "LEAST", "LENGTH", "LOWER", "MAX", "MIN", "NOW", "NULLIF", "NVL", "NVL2", "RANK", "DENSE_RANK",
    "ROUND", "ROW_NUMBER", "SUBSTR", "SUBSTRING", "SUM", "TO_CHAR", "TO_DATE", "TO_NUMBER", "TRIM",
    "UPPER", "CAST", "LAG", "LEAD", "STRING_AGG", "GROUP_CONCAT", "LISTAGG", "JSON_EXTRACT",
    "JSONB_BUILD_OBJECT", "ARRAY_AGG", "GEN_RANDOM_UUID", "ABS", "FLOOR", "CEIL", "MOD", "REPLACE",
];

const TYPES: &[&str] = &[
    "BIGINT", "BIGSERIAL", "BINARY", "BIT", "BLOB", "BOOL", "BOOLEAN", "BYTEA", "CHAR", "CLOB", "DATE",
    "DATETIME", "DECIMAL", "DOUBLE", "ENUM", "FLOAT", "INT", "INTEGER", "JSON", "JSONB", "NUMBER",
    "NUMERIC", "NVARCHAR2", "RAW", "REAL", "SERIAL", "SMALLINT", "TEXT", "TIME", "TIMESTAMP",
    "TIMESTAMPTZ", "TINYINT", "UUID", "VARCHAR", "VARCHAR2", "PRECISION", "VARYING",
];

fn in_list(list: &[&str], word: &str) -> bool {
    word.len() <= 20 && {
        let mut buf = [0u8; 20];
        let up = &mut buf[..word.len()];
        up.copy_from_slice(word.as_bytes());
        up.make_ascii_uppercase();
        let up = std::str::from_utf8(up).unwrap_or("");
        list.contains(&up)
    }
}

pub fn is_keyword(word: &str) -> bool {
    in_list(KEYWORDS, word)
}

/// Words offered by the editor's completion popup, besides schema objects.
pub fn completion_keywords() -> impl Iterator<Item = &'static str> {
    KEYWORDS.iter().chain(FUNCTIONS).chain(TYPES).copied()
}

fn is_ident_start(c: char) -> bool {
    c.is_alphabetic() || c == '_'
}

fn is_ident_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '$' || c == '#'
}

/// Tokenizes `src`. Never fails: unterminated constructs run to end of input.
pub fn tokenize(src: &str, engine: Engine) -> Vec<Token> {
    let bytes = src.as_bytes();
    let mut tokens = Vec::with_capacity(src.len() / 3);
    let mut i = 0;
    let mut line_start = true; // only whitespace seen since last newline
    while i < src.len() {
        let start = i;
        let c = src[i..].chars().next().unwrap();
        let next = bytes.get(i + 1).copied().unwrap_or(0);
        let kind;
        if c.is_whitespace() {
            while i < src.len() {
                let ch = src[i..].chars().next().unwrap();
                if !ch.is_whitespace() {
                    break;
                }
                if ch == '\n' {
                    line_start = true;
                }
                i += ch.len_utf8();
            }
            tokens.push(Token { kind: TokenKind::Whitespace, start, end: i });
            continue;
        } else if c == '-' && next == b'-' || c == '#' && engine == Engine::MySql {
            i = src[i..].find('\n').map_or(src.len(), |p| i + p);
            kind = TokenKind::Comment;
        } else if c == '/' && next == b'*' {
            i = src[i + 2..].find("*/").map_or(src.len(), |p| i + 2 + p + 2);
            kind = TokenKind::Comment;
        } else if c == '/' && engine == Engine::Oracle && line_start && {
            let rest = &src[i + 1..];
            let eol = rest.find('\n').unwrap_or(rest.len());
            rest[..eol].trim().is_empty()
        } {
            i += 1;
            kind = TokenKind::SlashLine;
        } else if (c == 'q' || c == 'Q') && engine == Engine::Oracle && next == b'\'' && i + 2 < src.len() {
            // Oracle alternative quoting: q'[ ... ]'
            let open = src[i + 2..].chars().next().unwrap();
            let close = match open { '[' => ']', '{' => '}', '(' => ')', '<' => '>', o => o };
            let body = i + 2 + open.len_utf8();
            let pat = format!("{close}'");
            i = src[body..].find(&pat).map_or(src.len(), |p| body + p + pat.len());
            kind = TokenKind::String;
        } else if c == '\'' || (c == 'E' || c == 'e' || c == 'N' || c == 'n') && next == b'\'' {
            if c != '\'' {
                i += 1;
            }
            i += 1;
            let backslash_escapes = engine == Engine::MySql || c == 'E' || c == 'e';
            while i < src.len() {
                let b = bytes[i];
                if backslash_escapes && b == b'\\' {
                    i += 2;
                } else if b == b'\'' {
                    if bytes.get(i + 1) == Some(&b'\'') {
                        i += 2;
                    } else {
                        i += 1;
                        break;
                    }
                } else {
                    i += 1;
                }
            }
            i = i.min(src.len());
            kind = TokenKind::String;
        } else if c == '"' || c == '`' && engine == Engine::MySql {
            let q = c as u8;
            i += 1;
            while i < src.len() {
                if bytes[i] == q {
                    if bytes.get(i + 1) == Some(&q) {
                        i += 2;
                        continue;
                    }
                    i += 1;
                    break;
                }
                i += 1;
            }
            kind = if engine == Engine::MySql && c == '"' { TokenKind::String } else { TokenKind::QuotedIdent };
        } else if c == '$' && engine == Engine::Postgres && (next == b'$' || (next as char).is_alphabetic() || next == b'_') {
            // Dollar quote $tag$ ... $tag$, or a positional parameter like $1.
            let tag_end = src[i + 1..].find('$').map(|p| i + 1 + p);
            let tag_ok = tag_end.is_some_and(|e| src[i + 1..e].chars().all(is_ident_char));
            if let (Some(e), true) = (tag_end, tag_ok) {
                let tag = &src[i..=e];
                let body = e + 1;
                i = src[body..].find(tag).map_or(src.len(), |p| body + p + tag.len());
                kind = TokenKind::String;
            } else {
                i += 1;
                kind = TokenKind::Punct;
            }
        } else if c == '$' && engine == Engine::Postgres && next.is_ascii_digit()
            || (c == ':' && (is_ident_start(next as char) || next.is_ascii_digit()) && engine == Engine::Oracle)
            || c == '?'
        {
            i += 1;
            while i < src.len() && is_ident_char(bytes[i] as char) {
                i += 1;
            }
            kind = TokenKind::Param;
        } else if c.is_ascii_digit() || c == '.' && next.is_ascii_digit() {
            while i < src.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'.' || bytes[i] == b'_') {
                // allow exponent sign: 1e-5
                if (bytes[i] == b'e' || bytes[i] == b'E') && matches!(bytes.get(i + 1), Some(b'+' | b'-')) {
                    i += 1;
                }
                i += 1;
            }
            kind = TokenKind::Number;
        } else if is_ident_start(c) {
            while i < src.len() {
                let ch = src[i..].chars().next().unwrap();
                if !is_ident_char(ch) {
                    break;
                }
                i += ch.len_utf8();
            }
            let word = &src[start..i];
            let followed_by_paren = src[i..].trim_start().starts_with('(');
            kind = if in_list(TYPES, word) {
                TokenKind::Type
            } else if in_list(KEYWORDS, word) {
                TokenKind::Keyword
            } else if followed_by_paren && in_list(FUNCTIONS, word) || followed_by_paren {
                TokenKind::Function
            } else {
                TokenKind::Ident
            };
        } else if c == ';' {
            i += 1;
            kind = TokenKind::Semicolon;
        } else if "+-*/<>=!|&%^~:@".contains(c) {
            i += c.len_utf8();
            while i < src.len() && "+-*/<>=!|&%^~:@".contains(bytes[i] as char) && !(bytes[i] == b'-' && bytes.get(i + 1) == Some(&b'-')) {
                i += 1;
            }
            kind = TokenKind::Operator;
        } else {
            i += c.len_utf8();
            kind = TokenKind::Punct;
        }
        line_start = false;
        tokens.push(Token { kind, start, end: i.min(src.len()) });
    }
    tokens
}

/// Upper-cased first keyword of a statement, skipping comments and parens.
pub fn first_keyword(stmt: &str) -> String {
    for t in tokenize(stmt, Engine::Postgres) {
        match t.kind {
            TokenKind::Whitespace | TokenKind::Comment | TokenKind::Punct => continue,
            TokenKind::Keyword | TokenKind::Ident | TokenKind::Type | TokenKind::Function => {
                return stmt[t.start..t.end].to_ascii_uppercase();
            }
            _ => return String::new(),
        }
    }
    String::new()
}

/// The first `n` words of a statement, upper-cased, skipping comments and punctuation.
pub fn leading_keywords(stmt: &str, n: usize) -> Vec<String> {
    let mut out = Vec::with_capacity(n);
    for t in tokenize(stmt, Engine::Postgres) {
        if out.len() >= n {
            break;
        }
        match t.kind {
            TokenKind::Whitespace | TokenKind::Comment | TokenKind::Punct => continue,
            TokenKind::Keyword | TokenKind::Ident | TokenKind::Type | TokenKind::Function => {
                out.push(stmt[t.start..t.end].to_ascii_uppercase());
            }
            _ => break,
        }
    }
    out
}

/// How a successfully executed statement changes the session's transaction state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TxnEffect {
    Opens,
    Closes,
    None,
}

/// Whether the error `message` of a failed statement means the server rolled
/// the whole transaction back: a MySQL / MariaDB deadlock, error 1213 (read
/// from the `ERROR 1213 (40001): ...` prefix the MySQL backend renders, so a
/// server with localized messages is recognized too). PostgreSQL keeps the
/// aborted transaction until ROLLBACK; Oracle rolls back only the statement.
pub fn server_rolled_back(engine: Engine, message: &str) -> bool {
    engine == Engine::MySql && message.starts_with("ERROR 1213 ")
}

/// Whether the error `message` of a failed COMMIT means the server ended the
/// transaction by rolling it back (a deferred constraint or a serialization
/// failure found at commit). PostgreSQL always ends the transaction when its
/// COMMIT fails; Oracle says so with ORA-02091. A failed MySQL COMMIT leaves
/// it as it was.
pub fn failed_commit_rolled_back(engine: Engine, message: &str) -> bool {
    match engine {
        Engine::Postgres => true,
        Engine::Oracle => message.contains("ORA-02091"),
        Engine::MySql => false,
    }
}

/// Classifies `stmt` for transaction tracking.
///
/// PostgreSQL / MySQL run in autocommit mode: only `BEGIN` / `START TRANSACTION`
/// open a transaction; `COMMIT`, `ROLLBACK`, `END`, `ABORT` close it (MySQL DDL
/// commits implicitly). Oracle never autocommits: any DML opens one, and
/// `COMMIT`, `ROLLBACK` or DDL (implicit commit) close it. `ROLLBACK TO
/// [SAVEPOINT]` never closes.
pub fn txn_effect(stmt: &str, engine: Engine) -> TxnEffect {
    let w = leading_keywords(stmt, 2);
    let first = w.first().map(String::as_str).unwrap_or("");
    let second = w.get(1).map(String::as_str).unwrap_or("");
    match first {
        "COMMIT" => return TxnEffect::Closes,
        "ROLLBACK" if second == "TO" => return TxnEffect::None,
        "ROLLBACK" => return TxnEffect::Closes,
        _ => {}
    }
    match engine {
        Engine::Postgres | Engine::MySql => match first {
            "BEGIN" => TxnEffect::Opens,
            "START" if second == "TRANSACTION" => TxnEffect::Opens,
            "END" | "ABORT" if engine == Engine::Postgres => TxnEffect::Closes,
            "CREATE" | "ALTER" | "DROP" | "TRUNCATE" | "RENAME" | "LOCK" if engine == Engine::MySql => {
                TxnEffect::Closes
            }
            _ => TxnEffect::None,
        },
        Engine::Oracle => match first {
            "INSERT" | "UPDATE" | "DELETE" | "MERGE" | "LOCK" => TxnEffect::Opens,
            "CREATE" | "ALTER" | "DROP" | "TRUNCATE" | "RENAME" | "GRANT" | "REVOKE" | "COMMENT" => {
                TxnEffect::Closes
            }
            _ => TxnEffect::None,
        },
    }
}

/// Does this Oracle statement open a PL/SQL block (terminated by `/`, not `;`)?
fn is_plsql_block(words: &[String]) -> bool {
    let w: Vec<&str> = words.iter().map(String::as_str).collect();
    match w.as_slice() {
        ["BEGIN", ..] | ["DECLARE", ..] => true,
        ["CREATE", rest @ ..] => {
            let rest: Vec<&str> = rest.iter().copied().filter(|x| !matches!(*x, "OR" | "REPLACE" | "EDITIONABLE" | "NONEDITIONABLE")).collect();
            matches!(rest.first(), Some(&("PROCEDURE" | "FUNCTION" | "PACKAGE" | "TRIGGER" | "TYPE")))
        }
        _ => false,
    }
}

/// Splits a script into executable statements, dropping empty ones, comments
/// before a statement and the trailing `;` (which Oracle rejects outside PL/SQL).
pub fn split_statements(src: &str, engine: Engine) -> Vec<String> {
    split_with_ranges(src, engine).into_iter().map(|r| src[r].trim().to_string()).collect()
}

/// Like [`split_statements`] but returns the byte ranges of each statement in `src`
/// (without terminator), used for "run statement at cursor".
pub fn split_with_ranges(src: &str, engine: Engine) -> Vec<std::ops::Range<usize>> {
    let tokens = tokenize(src, engine);
    let mut out = Vec::new();
    let mut start: Option<usize> = None;
    let mut lead_words: Vec<String> = Vec::new();
    let mut plsql = false;
    let mut last_end = 0;
    let flush = |start: &mut Option<usize>, end: usize, out: &mut Vec<std::ops::Range<usize>>| {
        if let Some(s) = start.take() {
            out.push(s..end);
        }
    };
    for t in &tokens {
        match t.kind {
            TokenKind::Whitespace | TokenKind::Comment => {
                continue;
            }
            TokenKind::Semicolon if !plsql => {
                flush(&mut start, last_end, &mut out);
                lead_words.clear();
                last_end = t.end;
                continue;
            }
            TokenKind::SlashLine => {
                // In PL/SQL the block keeps its final `END;`.
                flush(&mut start, last_end, &mut out);
                lead_words.clear();
                plsql = false;
                last_end = t.end;
                continue;
            }
            _ => {}
        }
        if start.is_none() {
            start = Some(t.start);
        }
        if lead_words.len() < 4 && matches!(t.kind, TokenKind::Keyword | TokenKind::Ident | TokenKind::Type | TokenKind::Function) {
            lead_words.push(src[t.start..t.end].to_ascii_uppercase());
            if engine == Engine::Oracle && is_plsql_block(&lead_words) {
                plsql = true;
            }
        }
        last_end = t.end;
    }
    flush(&mut start, last_end, &mut out);
    out.retain(|r| !src[r.clone()].trim().is_empty());
    out
}

/// The statement containing (or immediately preceding) byte offset `cursor`.
pub fn statement_at(src: &str, cursor: usize, engine: Engine) -> Option<std::ops::Range<usize>> {
    let ranges = split_with_ranges(src, engine);
    ranges
        .iter()
        .find(|r| cursor >= r.start && cursor <= r.end)
        .or_else(|| ranges.iter().rev().find(|r| r.end <= cursor))
        .or_else(|| ranges.first())
        .cloned()
}

pub fn quote_ident(ident: &str, engine: Engine) -> String {
    let simple = ident.chars().next().is_some_and(|c| c.is_ascii_lowercase() || c == '_')
        && ident.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
        && !is_keyword(ident);
    match engine {
        Engine::MySql => format!("`{}`", ident.replace('`', "``")),
        Engine::Oracle => {
            let upper_simple = ident.chars().next().is_some_and(|c| c.is_ascii_uppercase())
                && ident.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_' || c == '$' || c == '#')
                && !is_keyword(ident);
            if upper_simple { ident.to_string() } else { format!("\"{}\"", ident.replace('"', "\"\"")) }
        }
        Engine::Postgres => {
            if simple { ident.to_string() } else { format!("\"{}\"", ident.replace('"', "\"\"")) }
        }
    }
}

/// SQL string literal. MySQL also treats backslash as an escape character.
pub fn quote_literal(s: &str, engine: Engine) -> String {
    let mut v = s.replace('\'', "''");
    if engine == Engine::MySql {
        v = v.replace('\\', "\\\\");
    }
    format!("'{v}'")
}

// ---------------------------------------------------------------------------
// Session schema
// ---------------------------------------------------------------------------

/// The statement that makes `schema` the session's current schema, exactly as
/// Jnana runs it (and as the schema menu shows it beforehand):
///
/// - PostgreSQL: `SET search_path TO <schema>[, <rest>]`. `search_path` is the
///   session's current path as `current_setting('search_path')` reports it;
///   its other entries are kept after the new head (minus `schema` itself), so
///   functions and types from `public` or extensions still resolve. Without a
///   known path the statement names `schema` alone.
/// - MySQL: ``USE `db` ``.
/// - Oracle: `ALTER SESSION SET CURRENT_SCHEMA = <schema>`.
///
/// Identifiers are quoted with [`quote_ident`] (always backticks for MySQL).
pub fn schema_switch_sql(engine: Engine, schema: &str, search_path: Option<&str>) -> String {
    match engine {
        Engine::Postgres => {
            let head = quote_ident(schema, engine);
            let mut parts = vec![head];
            if let Some(path) = search_path {
                parts.extend(split_search_path(path).into_iter().filter(|entry| !search_path_names(entry, schema)));
            }
            format!("SET search_path TO {}", parts.join(", "))
        }
        Engine::MySql => format!("USE {}", quote_ident(schema, engine)),
        Engine::Oracle => format!("ALTER SESSION SET CURRENT_SCHEMA = {}", quote_ident(schema, engine)),
    }
}

/// The entries of a PostgreSQL `search_path` value (`"$user", public`), as
/// written (quotes kept), in order.
pub fn split_search_path(path: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quoted = false;
    let mut chars = path.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' if quoted && chars.peek() == Some(&'"') => {
                cur.push_str("\"\"");
                chars.next();
            }
            '"' => {
                quoted = !quoted;
                cur.push('"');
            }
            ',' if !quoted => {
                let entry = cur.trim().to_string();
                if !entry.is_empty() {
                    out.push(entry);
                }
                cur.clear();
            }
            c => cur.push(c),
        }
    }
    let entry = cur.trim().to_string();
    if !entry.is_empty() {
        out.push(entry);
    }
    out
}

/// Whether a `search_path` entry as written names `schema`: a quoted entry
/// verbatim, an unquoted one case-folded as PostgreSQL folds it.
fn search_path_names(entry: &str, schema: &str) -> bool {
    match entry.strip_prefix('"').and_then(|e| e.strip_suffix('"')) {
        Some(inner) => inner.replace("\"\"", "\"") == schema,
        None => entry.to_lowercase() == schema,
    }
}

/// Whether a successful statement may have changed the session's current
/// schema, so Jnana reads it again afterwards.
///
/// - PostgreSQL: `SET`/`RESET` of `search_path` (or `SET SCHEMA`), `RESET ALL`,
///   `DISCARD ALL`, `set_config('search_path', …)`, and `ROLLBACK`/`ABORT`
///   (which undo a `SET` made inside the transaction).
/// - MySQL: `USE`, and `DROP DATABASE`/`DROP SCHEMA` (of the current one).
/// - Oracle: `ALTER SESSION SET CURRENT_SCHEMA`.
pub fn may_change_session_schema(stmt: &str, engine: Engine) -> bool {
    let w = leading_keywords(stmt, 3);
    let word = |i: usize| w.get(i).map(String::as_str).unwrap_or("");
    let lower = stmt.to_lowercase();
    match engine {
        Engine::Postgres => match word(0) {
            "SET" | "RESET" => {
                lower.contains("search_path") || word(1) == "SCHEMA" || (word(0) == "RESET" && word(1) == "ALL")
            }
            "DISCARD" => word(1) == "ALL",
            "ROLLBACK" | "ABORT" => true,
            "SELECT" => lower.contains("set_config") && lower.contains("search_path"),
            _ => false,
        },
        Engine::MySql => match word(0) {
            "USE" => true,
            "DROP" => matches!(word(1), "DATABASE" | "SCHEMA"),
            _ => false,
        },
        Engine::Oracle => word(0) == "ALTER" && word(1) == "SESSION" && lower.contains("current_schema"),
    }
}

/// The query that reads the session's current schema: one row, the schema
/// first; for PostgreSQL the `search_path` second.
pub fn current_schema_sql(engine: Engine) -> &'static str {
    match engine {
        Engine::Postgres => "SELECT current_schema(), current_setting('search_path')",
        Engine::MySql => "SELECT DATABASE()",
        Engine::Oracle => "SELECT SYS_CONTEXT('USERENV', 'CURRENT_SCHEMA') FROM dual",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_deadlock_is_recognized_by_its_number() {
        let en = "ERROR 1213 (40001): Deadlock found when trying to get lock; try restarting transaction";
        let de = "ERROR 1213 (40001): Beim Versuch, eine Sperre anzufordern, ist ein Deadlock aufgetreten";
        assert!(server_rolled_back(Engine::MySql, en));
        assert!(server_rolled_back(Engine::MySql, de), "localized message");
        // Another error that quotes the phrase keeps the transaction.
        assert!(!server_rolled_back(Engine::MySql, "ERROR 1644 (45000): Deadlock found in batch 7"));
        assert!(!server_rolled_back(Engine::Postgres, en));
    }

    #[test]
    fn a_failed_commit_that_rolled_back() {
        let pg = "ERROR: insert or update on table \"o\" violates foreign key constraint \"o_c_fk\"";
        assert!(failed_commit_rolled_back(Engine::Postgres, pg));
        assert!(failed_commit_rolled_back(Engine::Oracle, "ORA-02091: transaction rolled back\nORA-02291: integrity constraint"));
        assert!(!failed_commit_rolled_back(Engine::Oracle, "ORA-01031: insufficient privileges"));
        assert!(!failed_commit_rolled_back(Engine::MySql, "ERROR 1180 (HY000): Got error 1 during COMMIT"));
    }

    #[test]
    fn schema_switch_statements() {
        assert_eq!(schema_switch_sql(Engine::Postgres, "analytics", None), "SET search_path TO analytics");
        assert_eq!(
            schema_switch_sql(Engine::Postgres, "analytics", Some("\"$user\", public")),
            "SET search_path TO analytics, \"$user\", public"
        );
        // The new head is not repeated further down the path.
        assert_eq!(
            schema_switch_sql(Engine::Postgres, "public", Some("analytics, \"$user\", public")),
            "SET search_path TO public, analytics, \"$user\""
        );
        assert_eq!(
            schema_switch_sql(Engine::Postgres, "Sales", Some("\"Sales\", sales")),
            "SET search_path TO \"Sales\", sales"
        );
        assert_eq!(schema_switch_sql(Engine::MySql, "shop", None), "USE `shop`");
        assert_eq!(schema_switch_sql(Engine::MySql, "my`db", None), "USE `my``db`");
        assert_eq!(schema_switch_sql(Engine::Oracle, "JNANA", None), "ALTER SESSION SET CURRENT_SCHEMA = JNANA");
        assert_eq!(schema_switch_sql(Engine::Oracle, "mixed", None), "ALTER SESSION SET CURRENT_SCHEMA = \"mixed\"");
    }

    #[test]
    fn search_path_entries() {
        assert_eq!(split_search_path("\"$user\", public"), ["\"$user\"", "public"]);
        assert_eq!(split_search_path("\"a,b\" , c"), ["\"a,b\"", "c"]);
        assert_eq!(split_search_path("\"x\"\"y\",z"), ["\"x\"\"y\"", "z"]);
        assert!(split_search_path("").is_empty());
        assert!(search_path_names("PUBLIC", "public"));
        assert!(!search_path_names("\"PUBLIC\"", "public"));
        assert!(search_path_names("\"x\"\"y\"", "x\"y"));
    }

    #[test]
    fn statements_that_may_change_the_schema() {
        for (s, e) in [
            ("SET search_path TO analytics", Engine::Postgres),
            ("set local search_path = x", Engine::Postgres),
            ("SET SCHEMA 'x'", Engine::Postgres),
            ("reset all", Engine::Postgres),
            ("DISCARD ALL", Engine::Postgres),
            ("rollback", Engine::Postgres),
            ("select set_config('search_path', 'x', false)", Engine::Postgres),
            ("use shop", Engine::MySql),
            ("DROP DATABASE scratch", Engine::MySql),
            ("alter session set current_schema = HR", Engine::Oracle),
        ] {
            assert!(may_change_session_schema(s, e), "{s}");
        }
        for (s, e) in [
            ("SET statement_timeout = '1s'", Engine::Postgres),
            ("SELECT 1", Engine::Postgres),
            ("use shop", Engine::Postgres),
            ("DROP TABLE t", Engine::MySql),
            ("alter session set nls_date_format = 'YYYY'", Engine::Oracle),
        ] {
            assert!(!may_change_session_schema(s, e), "{s}");
        }
    }

    #[test]
    fn splits_simple() {
        let s = "select 1; select 'a;b';\n-- c;\nselect 2";
        assert_eq!(split_statements(s, Engine::Postgres), vec!["select 1", "select 'a;b'", "select 2"]);
    }

    #[test]
    fn dollar_quotes() {
        let s = "create function f() returns int as $$ begin return 1; end $$ language plpgsql; select 1";
        let v = split_statements(s, Engine::Postgres);
        assert_eq!(v.len(), 2);
        assert!(v[0].ends_with("plpgsql"));
    }

    #[test]
    fn oracle_plsql_block() {
        let s = "select * from dual;\nbegin\n  null;\n  dbms_output.put_line('x;y');\nend;\n/\nselect 2 from dual";
        let v = split_statements(s, Engine::Oracle);
        assert_eq!(v.len(), 3, "{v:?}");
        assert!(v[1].starts_with("begin") && v[1].ends_with("end;"));
    }

    #[test]
    fn mysql_backticks_and_hash_comments() {
        let s = "select `a;b` from t; # note;\nselect 2";
        let v = split_statements(s, Engine::MySql);
        assert_eq!(v, vec!["select `a;b` from t", "select 2"]);
    }

    #[test]
    fn statement_at_cursor() {
        let s = "select 1;\n\nselect 2;";
        let r = statement_at(s, 12, Engine::Postgres).unwrap();
        assert_eq!(&s[r], "select 2");
    }

    #[test]
    fn quoting() {
        assert_eq!(quote_ident("orders", Engine::Postgres), "orders");
        assert_eq!(quote_ident("Orders", Engine::Postgres), "\"Orders\"");
        assert_eq!(quote_ident("ORDERS", Engine::Oracle), "ORDERS");
        assert_eq!(quote_ident("x`y", Engine::MySql), "`x``y`");
        assert_eq!(quote_literal("it's", Engine::Postgres), "'it''s'");
    }

    #[test]
    fn transaction_effects() {
        use TxnEffect::*;
        assert_eq!(txn_effect("begin", Engine::Postgres), Opens);
        assert_eq!(txn_effect("START TRANSACTION READ ONLY", Engine::MySql), Opens);
        assert_eq!(txn_effect("-- x\ncommit", Engine::MySql), Closes);
        assert_eq!(txn_effect("end", Engine::Postgres), Closes);
        assert_eq!(txn_effect("rollback to savepoint a", Engine::Postgres), None);
        assert_eq!(txn_effect("update t set a = 1", Engine::Postgres), None);
        assert_eq!(txn_effect("update t set a = 1", Engine::Oracle), Opens);
        assert_eq!(txn_effect("begin null; end;", Engine::Oracle), None);
        assert_eq!(txn_effect("create table t (a int)", Engine::Oracle), Closes);
        assert_eq!(txn_effect("select 1 from dual", Engine::Oracle), None);
    }
}
