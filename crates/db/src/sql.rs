//! A small, allocation-light SQL lexer shared by the editor (syntax highlighting)
//! and the executor (statement splitting). It understands the quoting rules of
//! all three dialects: PostgreSQL dollar quotes, MySQL backticks, Oracle `q'[...]'`
//! literals and `/`-terminated PL/SQL blocks.

use super::Engine;

mod compound;
mod delimiter;
mod edits;
mod table_query;

use compound::{AtomicBody, Compound};
pub use edits::{EditColumn, EditPlan, EditStep, RowChange, edit_order, edit_plan};
pub use table_query::{
    Aggregate, DEFAULT_TABLE_LIMIT, Filter, FilterKind, FilterOp, LIMIT_CHOICES, TableQuery, TableRef, aggregate_query, can_search,
    check_value, condition, insert_list, insert_literal, insert_statement, is_negative_zero, is_number, literal, literal_in,
    no_literal, table_count_query, table_query, table_query_page, where_clause,
};
pub(crate) use table_query::{is_binary_float_value, is_hex, is_iso_datetime_prefix, oracle_temporal, parse_bool};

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
    // Bare, these read the current user (PostgreSQL, Oracle): a column so
    // named must be quoted.
    "USER", "CURRENT_USER", "SESSION_USER",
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

/// What an unquoted name goes on with. `#` is part of one only on Oracle
/// (the rules with `/` blocks): on MySQL it starts a comment, on PostgreSQL
/// it is an operator.
fn is_ident_char(c: char, rules: &LexRules) -> bool {
    c.is_alphanumeric() || c == '_' || c == '$' || c == '#' && rules.slash_blocks
}

/// What of a session's settings changes how its text is read, as the server
/// last said.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ServerSettings {
    /// A backslash escapes in an ordinary string (MySQL without
    /// `NO_BACKSLASH_ESCAPES`; PostgreSQL with `standard_conforming_strings`
    /// off).
    pub backslash_escapes: bool,
    /// MySQL's `ANSI_QUOTES`.
    pub ansi_quotes: bool,
}

/// The lexical rules of a dialect (see [`crate::engine::Dialect::lex_rules`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LexRules {
    /// `#` starts a line comment.
    pub hash_comments: bool,
    /// A line holding only `/` ends a statement; PL/SQL blocks run to it.
    pub slash_blocks: bool,
    /// `q'[ … ]'` strings.
    pub q_quotes: bool,
    /// A backslash escapes in every string (not only `E'…'`).
    pub backslash_escapes: bool,
    /// Backticks quote identifiers and `"` quotes strings.
    pub backticks: bool,
    /// `$tag$ … $tag$` strings and `$1` parameters.
    pub dollar_quotes: bool,
    /// `:name` / `:1` parameters.
    pub colon_params: bool,
    /// `/*! … */` comments hold statements the server runs.
    pub executable_comments: bool,
    /// A stored program (`CREATE PROCEDURE … BEGIN … END`) keeps the `;`
    /// inside its body: it is one statement (MySQL, without `DELIMITER`).
    pub compound_blocks: bool,
    /// `/* … /* … */ … */` nests (PostgreSQL): a comment ends at its own `*/`.
    pub nested_comments: bool,
    /// `--` starts a comment only before a space, a control character or the
    /// end (MySQL: `1--1` is two minuses).
    pub dash_needs_space: bool,
    /// A lone carriage return ends a `--` comment (PostgreSQL).
    pub cr_ends_comment: bool,
    /// `E'…'` is a string with backslash escapes (PostgreSQL).
    pub e_strings: bool,
    /// `BEGIN ATOMIC … END`, a SQL function's body, keeps its `;`
    /// (PostgreSQL 14+).
    pub atomic_bodies: bool,
    /// `"…"` is a name, with no backslash escapes (MySQL's `ANSI_QUOTES`):
    /// only in [`readings`], the server's setting not being known.
    pub ansi_quotes: bool,
    /// The content of `/*! … */` is read as code, its markers as blanks:
    /// only in [`readings`].
    pub executable_inline: bool,
}

/// Every way the server may read text written for `rules`: theirs, by the
/// session's `known` settings where Jnana has them and otherwise by each of
/// those it can't be sure of (MySQL's `NO_BACKSLASH_ESCAPES` and
/// `ANSI_QUOTES`, PostgreSQL's `standard_conforming_strings` off), and with
/// MySQL's executable comments run as they stand. Where one of them finds a
/// write, the statement is judged by it.
pub(crate) fn readings(text: &str, rules: &LexRules, known: Option<ServerSettings>) -> Vec<LexRules> {
    let mysql = rules.executable_comments;
    let mut rules = *rules;
    if let Some(k) = known
        && (mysql || rules.e_strings)
    {
        rules.backslash_escapes = k.backslash_escapes;
        rules.ansi_quotes = mysql && k.ansi_quotes;
    }
    let mut out = vec![rules];
    let mut vary = |applies: bool, change: fn(&mut LexRules)| {
        if !applies {
            return;
        }
        for mut other in out.clone() {
            change(&mut other);
            if !out.contains(&other) {
                out.push(other);
            }
        }
    };
    let unsure = known.is_none();
    vary(unsure && (mysql || rules.e_strings) && text.contains('\\'), |r| r.backslash_escapes = !r.backslash_escapes);
    vary(unsure && mysql && text.contains('"'), |r| r.ansi_quotes = true);
    vary(mysql && (text.contains("/*!") || text.contains("/*M!")), |r| r.executable_inline = true);
    out
}

/// Whether every string, name and comment of `text` ends, read by `rules`:
/// otherwise the server refuses it as a syntax error and runs none of it.
pub(crate) fn finished(text: &str, rules: &LexRules) -> bool {
    !lex_checked(text, rules).1
}

/// Whether the `--` at `at` starts a comment by `rules`.
pub(crate) fn dash_comment(bytes: &[u8], at: usize, rules: &LexRules) -> bool {
    bytes.get(at) == Some(&b'-')
        && bytes.get(at + 1) == Some(&b'-')
        && (!rules.dash_needs_space || bytes.get(at + 2).is_none_or(|b| b.is_ascii_whitespace() || b.is_ascii_control()))
}

/// The end of the line a comment starting at `from` runs to.
fn line_comment_end(src: &str, from: usize, rules: &LexRules) -> usize {
    let end = src[from..].find(|c| c == '\n' || (rules.cr_ends_comment && c == '\r'));
    end.map_or(src.len(), |p| from + p)
}

impl LexRules {
    /// Standard SQL as PostgreSQL extends it: the rules used to read words
    /// when no engine is known.
    pub const STANDARD: LexRules = LexRules {
        hash_comments: false,
        slash_blocks: false,
        q_quotes: false,
        backslash_escapes: false,
        backticks: false,
        dollar_quotes: true,
        colon_params: false,
        executable_comments: false,
        compound_blocks: false,
        nested_comments: true,
        dash_needs_space: false,
        cr_ends_comment: true,
        e_strings: true,
        atomic_bodies: true,
        ansi_quotes: false,
        executable_inline: false,
    };

    /// The rules to read `sql` with when the engine is unknown: backticks
    /// mean MySQL quoting, otherwise standard double quotes.
    pub fn hint(sql: &str) -> &'static LexRules {
        if sql.contains('`') { &crate::engine::mysql::dialect::LEX } else { &LexRules::STANDARD }
    }
}

/// Tokenizes `src`. Never fails: unterminated constructs run to end of input.
pub fn tokenize(src: &str, engine: Engine) -> Vec<Token> {
    engine.dialect().tokenize(src)
}

/// Where the quote of `q'…'` or `nq'…'` starting at `at` is.
fn q_quote(bytes: &[u8], at: usize) -> Option<usize> {
    let quote = match bytes.get(at)? {
        b'q' | b'Q' => at + 1,
        b'n' | b'N' if matches!(bytes.get(at + 1), Some(b'q' | b'Q')) => at + 2,
        _ => return None,
    };
    (bytes.get(quote) == Some(&b'\'')).then_some(quote)
}

/// The end of the block comment opening at `start` (past its `*/`; the
/// input's end when unterminated), and whether it ends. `nested`: each `/*`
/// inside needs its own `*/` (PostgreSQL).
fn block_comment_end(src: &str, start: usize, nested: bool) -> (usize, bool) {
    if !nested {
        return src[start + 2..].find("*/").map_or((src.len(), false), |p| (start + 2 + p + 2, true));
    }
    let bytes = src.as_bytes();
    let (mut depth, mut i) = (1usize, start + 2);
    while i + 1 < bytes.len() {
        match (bytes[i], bytes[i + 1]) {
            (b'/', b'*') => {
                depth += 1;
                i += 2;
            }
            (b'*', b'/') => {
                depth -= 1;
                i += 2;
                if depth == 0 {
                    return (i, true);
                }
            }
            _ => i += 1,
        }
    }
    (src.len(), false)
}

/// Tokenizes `src` by `rules`.
pub fn lex(src: &str, rules: &LexRules) -> Vec<Token> {
    lex_checked(src, rules).0
}

/// [`lex`], and whether a string, a name or a comment runs to the end of the
/// input without being closed.
fn lex_checked(src: &str, rules: &LexRules) -> (Vec<Token>, bool) {
    let mut unfinished = false;
    let bytes = src.as_bytes();
    let mut tokens = Vec::with_capacity(src.len() / 3);
    let mut i = 0;
    let mut line_start = true; // only whitespace seen since last newline
    while i < src.len() {
        let start = i;
        let c = src[i..].chars().next().unwrap();
        let next = bytes.get(i + 1).copied().unwrap_or(0);
        // The character after `c`, whole (`next` is its first byte).
        let after = src[i + c.len_utf8()..].chars().next().unwrap_or('\0');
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
        } else if c == '-' && dash_comment(bytes, i, rules) || c == '#' && rules.hash_comments {
            i = line_comment_end(src, i, rules);
            kind = TokenKind::Comment;
        } else if rules.executable_inline && (src[i..].starts_with("/*!") || src[i..].starts_with("/*M!")) {
            // The marker and its version number: blank.
            i += if next == b'*' && bytes.get(i + 2) == Some(&b'M') { 4 } else { 3 };
            while bytes.get(i).is_some_and(u8::is_ascii_digit) {
                i += 1;
            }
            kind = TokenKind::Whitespace;
        } else if rules.executable_inline && c == '*' && next == b'/' {
            i += 2;
            kind = TokenKind::Whitespace;
        } else if c == '/' && next == b'*' {
            let (end, closed) = block_comment_end(src, i, rules.nested_comments);
            unfinished |= !closed;
            i = end;
            kind = TokenKind::Comment;
        } else if c == '/' && rules.slash_blocks && line_start && {
            let rest = &src[i + 1..];
            let eol = rest.find('\n').unwrap_or(rest.len());
            rest[..eol].trim().is_empty()
        } {
            i += 1;
            kind = TokenKind::SlashLine;
        } else if rules.q_quotes && q_quote(bytes, i).is_some_and(|quote| quote + 1 < src.len()) {
            // Oracle alternative quoting: q'[ ... ]' and nq'[ ... ]'.
            let quote = q_quote(bytes, i).unwrap_or(i + 1);
            let open = src[quote + 1..].chars().next().unwrap();
            let close = match open { '[' => ']', '{' => '}', '(' => ')', '<' => '>', o => o };
            let body = quote + 1 + open.len_utf8();
            let pat = format!("{close}'");
            let found = src[body..].find(&pat);
            unfinished |= found.is_none();
            i = found.map_or(src.len(), |p| body + p + pat.len());
            kind = TokenKind::String;
        } else if c == '\'' || (c == 'E' || c == 'e' || c == 'N' || c == 'n') && next == b'\'' {
            if c != '\'' {
                i += 1;
            }
            i += 1;
            let backslash_escapes = rules.backslash_escapes || rules.e_strings && (c == 'E' || c == 'e');
            let mut closed = false;
            while i < src.len() {
                let b = bytes[i];
                if backslash_escapes && b == b'\\' {
                    i += 2;
                } else if b == b'\'' {
                    if bytes.get(i + 1) == Some(&b'\'') {
                        i += 2;
                    } else {
                        i += 1;
                        closed = true;
                        break;
                    }
                } else {
                    i += 1;
                }
            }
            unfinished |= !closed;
            i = i.min(src.len());
            kind = TokenKind::String;
        } else if c == '"' || c == '`' && rules.backticks {
            let q = c as u8;
            // MySQL's "…" is a string, escapes and all, unless ANSI_QUOTES.
            let escapes = q == b'"' && rules.backticks && rules.backslash_escapes && !rules.ansi_quotes;
            i += 1;
            let mut closed = false;
            while i < src.len() {
                if escapes && bytes[i] == b'\\' {
                    i += 2;
                    continue;
                }
                if bytes[i] == q {
                    if bytes.get(i + 1) == Some(&q) {
                        i += 2;
                        continue;
                    }
                    i += 1;
                    closed = true;
                    break;
                }
                i += 1;
            }
            unfinished |= !closed;
            kind = if rules.backticks && c == '"' { TokenKind::String } else { TokenKind::QuotedIdent };
        } else if c == '$' && rules.dollar_quotes && (after == '$' || is_ident_start(after)) {
            // Dollar quote $tag$ ... $tag$, or a positional parameter like $1.
            let tag_end = src[i + 1..].find('$').map(|p| i + 1 + p);
            let tag_ok = tag_end.is_some_and(|e| src[i + 1..e].chars().all(|t| t.is_alphanumeric() || t == '_'));
            if let (Some(e), true) = (tag_end, tag_ok) {
                let tag = &src[i..=e];
                let body = e + 1;
                let found = src[body..].find(tag);
                unfinished |= found.is_none();
                i = found.map_or(src.len(), |p| body + p + tag.len());
                kind = TokenKind::String;
            } else {
                i += 1;
                kind = TokenKind::Punct;
            }
        } else if c == '$' && rules.dollar_quotes && next.is_ascii_digit()
            || (c == ':' && (is_ident_start(after) || next.is_ascii_digit()) && rules.colon_params)
            || c == '?'
        {
            i += 1;
            while let Some(ch) = src[i..].chars().next().filter(|ch| is_ident_char(*ch, rules)) {
                i += ch.len_utf8();
            }
            kind = TokenKind::Param;
        } else if c.is_ascii_digit() || c == '.' && next.is_ascii_digit() {
            // `0x1E`, `0b1`, `0o7` have no exponent: a `-` after them is one.
            let based = c == '0' && matches!(next, b'x' | b'X' | b'b' | b'B' | b'o' | b'O');
            while i < src.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'.' || bytes[i] == b'_') {
                // allow exponent sign: 1e-5
                if !based
                    && matches!(bytes[i], b'e' | b'E')
                    && matches!(bytes.get(i + 1), Some(b'+' | b'-'))
                    && bytes.get(i + 2).is_some_and(u8::is_ascii_digit)
                {
                    i += 1;
                }
                i += 1;
            }
            kind = TokenKind::Number;
        } else if is_ident_start(c) {
            while i < src.len() {
                let ch = src[i..].chars().next().unwrap();
                if !is_ident_char(ch, rules) {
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
            // A comment starting here ends the operator, as the servers read it.
            while i < src.len()
                && "+-*/<>=!|&%^~:@".contains(bytes[i] as char)
                && !dash_comment(bytes, i, rules)
                && !(bytes[i] == b'/' && bytes.get(i + 1) == Some(&b'*'))
                && !(rules.executable_inline && bytes[i] == b'*' && bytes.get(i + 1) == Some(&b'/'))
            {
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
    (tokens, unfinished)
}

/// Upper-cased first keyword of a statement, skipping comments and parens.
pub fn first_keyword(stmt: &str) -> String {
    let tokens = lex(stmt, LexRules::hint(stmt));
    let word = |t: &Token| matches!(t.kind, TokenKind::Keyword | TokenKind::Ident | TokenKind::Type | TokenKind::Function);
    let mut significant = tokens.iter().filter(|t| !matches!(t.kind, TokenKind::Whitespace | TokenKind::Comment));
    let first = loop {
        match significant.next() {
            Some(t) if t.kind == TokenKind::Punct => continue,
            Some(t) if word(t) => break stmt[t.start..t.end].to_ascii_uppercase(),
            _ => return String::new(),
        }
    };
    if first != "WITH" {
        return first;
    }
    // A CTE: the main statement's verb is the first verb at the top level
    // after a CTE body has closed, except a CTE's name (after a comma):
    // `WITH a AS (…), b AS (…) [SEARCH …] DELETE …`.
    let mut depth = 0i32;
    let mut closed = false;
    let mut after_comma = false;
    for t in significant {
        let text = &stmt[t.start..t.end];
        match (t.kind, text) {
            (TokenKind::Punct, "(") => depth += 1,
            (TokenKind::Punct, ")") => {
                depth -= 1;
                closed |= depth == 0;
            }
            _ if depth == 0 && closed && !after_comma && word(t) => {
                let verb = text.to_ascii_uppercase();
                if matches!(verb.as_str(), "SELECT" | "INSERT" | "UPDATE" | "DELETE" | "MERGE" | "VALUES" | "TABLE") {
                    return verb;
                }
            }
            _ => {}
        }
        after_comma = depth == 0 && text == ",";
    }
    first
}

/// The first `n` words of a statement, upper-cased, skipping comments and punctuation.
pub fn leading_keywords(stmt: &str, n: usize) -> Vec<String> {
    let mut out = Vec::with_capacity(n);
    for t in lex(stmt, &LexRules::STANDARD) {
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

/// The name, quotes and all, a PostgreSQL `PREPARE TRANSACTION '…'` prepares
/// the open transaction under; `None` for any other statement.
pub(crate) fn prepared_as(stmt: &str) -> Option<String> {
    let mut words = lex(stmt, &LexRules::STANDARD).into_iter().filter(|t| !matches!(t.kind, TokenKind::Whitespace | TokenKind::Comment));
    let mut word = |want: &str| words.next().is_some_and(|t| stmt[t.start..t.end].eq_ignore_ascii_case(want));
    if !(word("PREPARE") && word("TRANSACTION")) {
        return None;
    }
    words.next().filter(|t| t.kind == TokenKind::String).map(|t| stmt[t.start..t.end].to_string())
}

/// How a successfully executed statement changes the session's transaction state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TxnEffect {
    Opens,
    Closes,
    None,
}

/// Whether the error `message` of a failed statement means the server rolled
/// the whole transaction back (a MySQL / MariaDB deadlock, error 1213).
/// PostgreSQL keeps the aborted transaction until ROLLBACK; Oracle rolls
/// back only the statement.
pub fn server_rolled_back(engine: Engine, message: &str) -> bool {
    engine.dialect().server_rolled_back(message)
}

/// Whether the error `message` of a failed COMMIT means the server ended the
/// transaction by rolling it back (a deferred constraint or a serialization
/// failure found at commit).
pub fn failed_commit_rolled_back(engine: Engine, message: &str) -> bool {
    engine.dialect().failed_commit_rolled_back(message)
}

/// Whether the error `message` of a statement that commits by itself leaves
/// it open whether the changes before it were committed: it may have come from
/// that commit. Judged after [`server_rolled_back`] and
/// [`failed_commit_rolled_back`].
pub fn commit_unproven(engine: Engine, message: &str) -> bool {
    engine.dialect().commit_unproven(message)
}

/// Classifies `stmt` for transaction tracking (see each engine's dialect).
/// `ROLLBACK TO [SAVEPOINT]` never closes.
pub fn txn_effect(stmt: &str, engine: Engine) -> TxnEffect {
    engine.dialect().txn_effect(stmt)
}

/// The engine-neutral part of [`txn_effect`]: `COMMIT` and `ROLLBACK` close,
/// `ROLLBACK TO` does nothing; `None` for anything else. Also returns the
/// first two words for the dialect's own rules.
pub(crate) fn txn_effect_common(stmt: &str) -> (Option<TxnEffect>, String, String) {
    let w = leading_keywords(stmt, 3);
    let first = w.first().cloned().unwrap_or_default();
    let second = w.get(1).cloned().unwrap_or_default();
    // `ROLLBACK [WORK | TRANSACTION] TO [SAVEPOINT] x` keeps the transaction.
    let to_savepoint = second == "TO" || (matches!(second.as_str(), "WORK" | "TRANSACTION") && w.get(2).is_some_and(|x| x == "TO"));
    let effect = match first.as_str() {
        "COMMIT" => Some(TxnEffect::Closes),
        "ROLLBACK" if to_savepoint => Some(TxnEffect::None),
        "ROLLBACK" => Some(TxnEffect::Closes),
        _ => None,
    };
    (effect, first, second)
}

/// Does this statement open a PL/SQL block (terminated by `/`, not `;`)?
fn is_plsql_block(words: &[String]) -> bool {
    let w: Vec<&str> = words.iter().map(String::as_str).collect();
    match w.as_slice() {
        ["BEGIN", ..] | ["DECLARE", ..] => true,
        ["CREATE", rest @ ..] => {
            let rest: Vec<&str> = rest.iter().copied().filter(|x| !matches!(*x, "OR" | "REPLACE" | "EDITIONABLE" | "NONEDITIONABLE")).collect();
            matches!(rest.first(), Some(&("PROCEDURE" | "FUNCTION" | "PACKAGE" | "TRIGGER" | "TYPE" | "LIBRARY" | "JAVA")))
        }
        _ => false,
    }
}

/// Whether the words `before`, `last` and `word` begin Oracle's PL/SQL
/// declarations of a query (`WITH FUNCTION`, `WITH PROCEDURE`), which only
/// `/` or the end of the text closes. Not `START WITH function`, a column.
fn declares_in_with(before: &str, last: &str, word: &str) -> bool {
    last == "WITH" && before != "START" && matches!(word, "FUNCTION" | "PROCEDURE")
}

/// Whether `statement` (Oracle) is a query with PL/SQL declarations.
pub(crate) fn is_with_function(statement: &str) -> bool {
    let (mut before, mut last) = (String::new(), String::new());
    for t in lex(statement, &crate::engine::oracle::dialect::LEX) {
        if matches!(t.kind, TokenKind::Whitespace | TokenKind::Comment) {
            continue;
        }
        let word = statement[t.start..t.end].to_ascii_uppercase();
        if declares_in_with(&before, &last, &word) {
            return true;
        }
        before = std::mem::replace(&mut last, word);
    }
    false
}

/// Whether a `;` after `statement` belongs to it: inside a body
/// (`BEGIN ATOMIC`, a compound statement), a parenthesis or a PL/SQL block.
/// The terminal's readers ask this, so they cut where the query tab does.
pub(crate) fn semicolon_inside(statement: &str, rules: &LexRules) -> bool {
    // On its own line: a trailing comment must not take it.
    let text = format!("{statement}\n;");
    split_plain(&text, rules).last().is_some_and(|r| r.end == text.len())
}

/// Splits a script into executable statements, dropping empty ones, comments
/// before a statement and the trailing `;` (which Oracle rejects outside PL/SQL).
pub fn split_statements(src: &str, engine: Engine) -> Vec<String> {
    split_with_ranges(src, engine).into_iter().map(|r| src[r].trim().to_string()).collect()
}

/// Like [`split_statements`] but returns the byte ranges of each statement in `src`
/// (without terminator), used for "run statement at cursor".
pub fn split_with_ranges(src: &str, engine: Engine) -> Vec<std::ops::Range<usize>> {
    engine.dialect().split(src)
}

/// [`split_with_ranges`] by lexical `rules`. MySQL's also obey the client's
/// `DELIMITER` lines, which are never part of a statement.
pub fn split_ranges(src: &str, rules: &LexRules) -> Vec<std::ops::Range<usize>> {
    if rules.compound_blocks && delimiter::mentioned(src) {
        return delimiter::split(src, rules).0;
    }
    split_plain(src, rules)
}

/// The delimiter a `DELIMITER` line before byte `offset` left in force;
/// `None` while it is `;` (and on engines without the command). Part of a
/// script run on its own (a selection, the statement at the cursor) goes
/// with a `DELIMITER` line of it in front, to be split as it is in place.
pub fn delimiter_at(src: &str, offset: usize, engine: Engine) -> Option<String> {
    let rules = engine.dialect().lex_rules();
    let before = src.get(..offset)?;
    if !rules.compound_blocks || !delimiter::mentioned(before) {
        return None;
    }
    Some(delimiter::split(before, rules).1).filter(|d| d != ";")
}

/// `engine`'s rules as a session with `settings` reads its text; the server's
/// defaults where nothing is known.
fn session_rules(engine: Engine, settings: Option<ServerSettings>) -> LexRules {
    let mut rules = *engine.dialect().lex_rules();
    if let Some(known) = settings
        && (rules.executable_comments || rules.e_strings)
    {
        rules.backslash_escapes = known.backslash_escapes;
        rules.ansi_quotes = rules.executable_comments && known.ansi_quotes;
    }
    rules
}

/// [`split_with_ranges`] as a session with `settings` reads `src`: what is
/// sent there is cut where its server ends a statement.
pub fn split_with_ranges_in(src: &str, engine: Engine, settings: Option<ServerSettings>) -> Vec<std::ops::Range<usize>> {
    match settings {
        None => split_with_ranges(src, engine),
        Some(_) => split_ranges(src, &session_rules(engine, settings)),
    }
}

/// [`split_statements`] as a session with `settings` reads `src`.
pub fn split_statements_in(src: &str, engine: Engine, settings: Option<ServerSettings>) -> Vec<String> {
    split_with_ranges_in(src, engine, settings).into_iter().map(|r| src[r].trim().to_string()).collect()
}

/// [`statement_at`] as a session with `settings` reads `src`.
pub fn statement_at_in(src: &str, cursor: usize, engine: Engine, settings: Option<ServerSettings>) -> Option<std::ops::Range<usize>> {
    statement_in(split_with_ranges_in(src, engine, settings), cursor)
}

/// Splits at `;` (and at a line's `/` where the dialect has it).
fn split_plain(src: &str, rules: &LexRules) -> Vec<std::ops::Range<usize>> {
    let tokens = lex(src, rules);
    let mut out = Vec::new();
    let mut start: Option<usize> = None;
    let mut lead_words: Vec<String> = Vec::new();
    let mut plsql = false;
    let mut last_end = 0;
    // A MySQL compound statement: which of its constructs are still open.
    let mut compound = Compound::default();
    let mut atomic = AtomicBody::default();
    // PostgreSQL: psql keeps a `;` inside parentheses (`CREATE RULE … DO (…;…)`).
    let mut parens = 0u32;
    // The two words before, for `WITH FUNCTION`; and where the statement
    // ends without a `;` that closes such a query.
    let (mut before, mut last) = (String::new(), String::new());
    let mut with_function = false;
    let mut tail_semicolon: Option<usize> = None;
    let flush = |start: &mut Option<usize>, end: usize, out: &mut Vec<std::ops::Range<usize>>| {
        if let Some(s) = start.take() {
            out.push(s..end);
        }
    };
    for t in &tokens {
        if t.kind == TokenKind::Semicolon {
            compound.before_semicolon();
        }
        match t.kind {
            TokenKind::Semicolon if compound.inside() || atomic.inside() || parens > 0 => {}
            // MySQL runs an executable comment (`/*! … */`, `/*M!… */`):
            // it is statement text, not a comment to drop.
            TokenKind::Comment if rules.executable_comments && is_executable_comment(&src[t.start..t.end]) => {}
            TokenKind::Whitespace | TokenKind::Comment => {
                continue;
            }
            TokenKind::Semicolon if !plsql => {
                flush(&mut start, last_end, &mut out);
                lead_words.clear();
                compound = Compound::default();
                atomic = AtomicBody::default();
                before.clear();
                last.clear();
                last_end = t.end;
                continue;
            }
            TokenKind::SlashLine => {
                // In PL/SQL the block keeps its final `END;`; a query with
                // declarations loses its own `;`.
                let end = tail_semicolon.filter(|_| with_function).unwrap_or(last_end);
                flush(&mut start, end, &mut out);
                lead_words.clear();
                plsql = false;
                with_function = false;
                before.clear();
                last.clear();
                last_end = t.end;
                continue;
            }
            _ => {}
        }
        if start.is_none() {
            start = Some(t.start);
            // `<<label>>` opens a block.
            plsql |= rules.slash_blocks && src[t.start..].starts_with("<<");
        }
        tail_semicolon = (t.kind == TokenKind::Semicolon).then_some(last_end);
        let word = matches!(t.kind, TokenKind::Keyword | TokenKind::Ident | TokenKind::Type | TokenKind::Function);
        if lead_words.len() < 6 && word {
            lead_words.push(src[t.start..t.end].to_ascii_uppercase());
            if rules.slash_blocks && is_plsql_block(&lead_words) {
                plsql = true;
            }
        }
        if rules.slash_blocks {
            let this = if word { src[t.start..t.end].to_ascii_uppercase() } else { String::new() };
            if declares_in_with(&before, &last, &this) {
                plsql = true;
                with_function = true;
            }
            before = std::mem::replace(&mut last, this);
        }
        if rules.atomic_bodies {
            match &src[t.start..t.end] {
                "(" => parens += 1,
                ")" => parens = parens.saturating_sub(1),
                _ => {}
            }
        }
        if rules.compound_blocks {
            compound.read(t.kind, &src[t.start..t.end]);
        }
        if rules.atomic_bodies {
            atomic.read(t.kind, &src[t.start..t.end]);
        }
        last_end = t.end;
    }
    let end = tail_semicolon.filter(|_| with_function).unwrap_or(last_end);
    flush(&mut start, end, &mut out);
    out.retain(|r| !src[r.clone()].trim().is_empty());
    out
}

/// Whether `comment` is a MySQL executable comment (`/*! … */`, MariaDB's
/// `/*M!… */`), which the server runs.
pub(crate) fn is_executable_comment(comment: &str) -> bool {
    comment.starts_with("/*!") || comment.starts_with("/*M!")
}

/// The statement containing (or immediately preceding) byte offset `cursor`.
pub fn statement_at(src: &str, cursor: usize, engine: Engine) -> Option<std::ops::Range<usize>> {
    statement_in(split_with_ranges(src, engine), cursor)
}

/// [`statement_at`] by lexical `rules` (no engine known: [`LexRules::STANDARD`]).
pub fn statement_at_by(src: &str, cursor: usize, rules: &LexRules) -> Option<std::ops::Range<usize>> {
    statement_in(split_ranges(src, rules), cursor)
}

fn statement_in(ranges: Vec<std::ops::Range<usize>>, cursor: usize) -> Option<std::ops::Range<usize>> {
    ranges
        .iter()
        .find(|r| cursor >= r.start && cursor <= r.end)
        .or_else(|| ranges.iter().rev().find(|r| r.end <= cursor))
        .or_else(|| ranges.first())
        .cloned()
}

pub fn quote_ident(ident: &str, engine: Engine) -> String {
    engine.dialect().quote_ident(ident)
}

/// Standard SQL quoting, when no engine is known: a lower-case simple name
/// as it is, anything else in double quotes.
pub fn quote_ident_standard(ident: &str) -> String {
    let simple = ident.chars().next().is_some_and(|c| c.is_ascii_lowercase() || c == '_')
        && ident.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
        && !is_keyword(ident)
        && !crate::reserved::is_reserved(Engine::Postgres, ident);
    if simple { ident.to_string() } else { crate::engine::double_quoted(ident) }
}

/// A standard SQL string literal, when no engine is known.
pub fn quote_literal_standard(s: &str) -> String {
    crate::engine::single_quoted(s, false)
}

/// SQL string literal with no session at hand (MySQL: the server's default,
/// backslashes doubled).
pub fn quote_literal(s: &str, engine: Engine) -> String {
    quote_literal_in(s, engine, crate::engine::LiteralStyle::default())
}

/// [`quote_literal`] as the session of `style` reads it.
pub fn quote_literal_in(s: &str, engine: Engine, style: crate::engine::LiteralStyle) -> String {
    engine.dialect().quote_literal(s, style)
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
    engine.dialect().schema_switch_sql(schema, search_path)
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
pub(crate) fn search_path_names(entry: &str, schema: &str) -> bool {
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
    engine.dialect().may_change_session_schema(stmt)
}

/// The query that reads the session's current schema: one row, the schema
/// first; for PostgreSQL the `search_path` second.
pub fn current_schema_sql(engine: Engine) -> &'static str {
    engine.dialect().current_schema_sql()
}

/// The SELECT, FROM, WHERE and ORDER BY of a table query (no limit, no `;`).
pub(crate) fn select_part<D: crate::engine::Dialect + ?Sized>(d: &D, target: &TableRef, q: &TableQuery) -> String {
    table_query::select_part(d, target, q)
}

/// Byte ranges of multi-word clauses the editor's SQL grammar does not
/// highlight: `FETCH FIRST|NEXT n ROW|ROWS ONLY|WITH TIES` and `OFFSET n
/// ROW|ROWS` (PostgreSQL and Oracle), plus, when `hierarchical`, Oracle's `CONNECT BY [NOCYCLE]`,
/// `START WITH` and `PRIOR`. Words are only marked inside those shapes, so a
/// column named `first` keeps its colour.
pub(crate) fn clause_keyword_ranges(sql: &str, rules: &LexRules, hierarchical: bool) -> Vec<std::ops::Range<usize>> {
    let tokens: Vec<_> = lex(sql, rules)
        .into_iter()
        .filter(|t| !matches!(t.kind, TokenKind::Whitespace | TokenKind::Comment))
        .collect();
    let word = |i: usize| tokens.get(i).map(|t| sql[t.start..t.end].to_ascii_uppercase()).unwrap_or_default();
    let is = |i: usize, options: &[&str]| {
        tokens.get(i).is_some_and(|t| !matches!(t.kind, TokenKind::String | TokenKind::QuotedIdent)) && options.contains(&word(i).as_str())
    };
    let mut marks = Vec::new();
    let mut mark = |i: usize| marks.push(tokens[i].start..tokens[i].end);
    let oracle = hierarchical;
    let mut i = 0;
    while i < tokens.len() {
        if is(i, &["FETCH"]) && is(i + 1, &["FIRST", "NEXT"]) {
            mark(i);
            mark(i + 1);
            let mut j = i + 2;
            if !is(j, &["ROW", "ROWS"]) {
                j += 1; // the count
            }
            if is(j, &["PERCENT"]) {
                mark(j);
                j += 1;
            }
            if is(j, &["ROW", "ROWS"]) {
                mark(j);
                j += 1;
                if is(j, &["ONLY"]) {
                    mark(j);
                    j += 1;
                } else if is(j, &["WITH"]) && is(j + 1, &["TIES"]) {
                    mark(j);
                    mark(j + 1);
                    j += 2;
                }
            }
            i = j;
            continue;
        }
        if is(i, &["OFFSET"]) && is(i + 2, &["ROW", "ROWS"]) {
            mark(i);
            mark(i + 2);
            i += 3;
            continue;
        }
        if oracle && is(i, &["CONNECT"]) && is(i + 1, &["BY"]) {
            mark(i);
            mark(i + 1);
            i += 2;
            if is(i, &["NOCYCLE"]) {
                mark(i);
                i += 1;
            }
            continue;
        }
        if oracle && is(i, &["START"]) && is(i + 1, &["WITH"]) {
            mark(i);
            mark(i + 1);
            i += 2;
            continue;
        }
        if oracle && is(i, &["PRIOR"]) {
            mark(i);
        }
        i += 1;
    }
    marks
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_mysql_stored_program_is_one_statement() {
        let f = "CREATE FUNCTION f() RETURNS int MODIFIES SQL DATA BEGIN INSERT INTO t VALUES (9, 9); RETURN 1; END";
        assert_eq!(split_statements(&format!("{f}; SELECT f()"), Engine::MySql), [f, "SELECT f()"]);
        let p = "CREATE DEFINER = `root`@`%` PROCEDURE p(x int) BEGIN\n  IF x > 0 THEN SELECT 1; ELSE SELECT 2; END IF;\n  \
                 SET @a = CASE x WHEN 1 THEN 'a' ELSE 'b' END;\n  CASE x WHEN 1 THEN SELECT 3; ELSE SELECT 4; END CASE;\n  \
                 lbl: LOOP LEAVE lbl; END LOOP;\n  BEGIN SELECT 5; END;\nEND";
        assert_eq!(split_statements(&format!("{p};\nSELECT 6;"), Engine::MySql), [p, "SELECT 6"]);
        // Without a body, and anywhere else, `;` still ends statements.
        assert_eq!(split_statements("CREATE FUNCTION g() RETURNS int RETURN 1; SELECT 1", Engine::MySql).len(), 2);
        assert_eq!(split_statements("BEGIN; UPDATE t SET a = 1; COMMIT", Engine::MySql).len(), 3);
    }

    #[test]
    fn a_mariadb_compound_statement_is_one_statement() {
        for whole in [
            "begin not atomic declare x int default 1; if x > 0 then select x; end if; end",
            "BEGIN NOT ATOMIC BEGIN SELECT 1; END; SELECT CASE WHEN 1 THEN IF(1, 2, 3) ELSE 4 END; END",
            "outer_block: BEGIN NOT ATOMIC LEAVE outer_block; END outer_block",
            "IF (1 > 0) THEN IF 2 > 1 THEN SELECT 1; END IF; ELSEIF 1 THEN SELECT IF(1, 2, 3); ELSE SELECT 3; END IF",
            "CASE 1 WHEN 1 THEN SELECT 'a'; ELSE SELECT CASE 2 WHEN 2 THEN 'b' END; END CASE",
            "WHILE @i < 3 DO SET @i = @i + 1; END WHILE",
            "l: LOOP SET @i = @i + 1; IF @i > 3 THEN LEAVE l; END IF; END LOOP l",
            "REPEAT SET @i = @i + 1; UNTIL @i > 3 END REPEAT",
            "FOR i IN 1..3 DO SELECT repeat('a', i); END FOR",
        ] {
            let script = format!("{whole};\nSELECT 9;");
            assert_eq!(split_statements(&script, Engine::MySql), [whole, "SELECT 9"], "{whole}");
        }
        // A transaction's BEGIN is its own statement.
        for script in ["BEGIN; SELECT IF(1, 2, 3); COMMIT", "begin work; select case when 1 then 2 end; commit"] {
            assert_eq!(split_statements(script, Engine::MySql).len(), 3, "{script}");
        }
        assert_eq!(split_statements("DROP TABLE IF EXISTS a; SELECT 1", Engine::MySql).len(), 2);
    }

    #[test]
    fn a_compound_block_is_a_write_not_a_transaction_start() {
        let block = "BEGIN NOT ATOMIC DELETE FROM t; END";
        assert_eq!(Engine::MySql.dialect().classify(block), crate::StatementClass::Write);
        assert_eq!(txn_effect(block, Engine::MySql), TxnEffect::None);
        assert_eq!(txn_effect("BEGIN", Engine::MySql), TxnEffect::Opens);
    }

    #[test]
    fn the_mysql_client_delimiter_is_obeyed_and_never_sent() {
        let body = "CREATE PROCEDURE p() BEGIN SELECT 1; SELECT ';//'; -- //\n END";
        for (line, delimiter) in [("DELIMITER //", "//"), ("delimiter $$", "$$"), ("  Delimiter ;;", ";;"), ("DELIMITER |", "|")] {
            let script = format!("DROP PROCEDURE IF EXISTS p;\n{line}\n{body}{delimiter}\nDELIMITER ;\nCALL p();");
            assert_eq!(split_statements(&script, Engine::MySql), ["DROP PROCEDURE IF EXISTS p", body, "CALL p()"], "{line}");
            let at = script.find("SELECT 1").unwrap();
            let range = statement_at(&script, at, Engine::MySql).unwrap();
            assert_eq!(&script[range], body);
            assert_eq!(delimiter_at(&script, at, Engine::MySql).as_deref(), Some(delimiter));
            assert_eq!(delimiter_at(&script, script.len(), Engine::MySql), None);
            // A selection of the body, with the delimiter it stands under.
            let selected = format!("DELIMITER {delimiter}\n{body}{delimiter}");
            assert_eq!(split_statements(&selected, Engine::MySql), [body]);
        }
        // No trailing delimiter, `$$` right after END, and `END$$` as one word.
        assert_eq!(split_statements("DELIMITER $$\nCREATE PROCEDURE p() BEGIN SELECT 1; END$$", Engine::MySql), [
            "CREATE PROCEDURE p() BEGIN SELECT 1; END"
        ]);
        // A body with no BEGIN stays whole; other statements go one by one.
        let p = "CREATE PROCEDURE p(x int) IF x THEN SELECT 1; END IF";
        assert_eq!(split_statements(&format!("DELIMITER //\n{p} //"), Engine::MySql), [p]);
        assert_eq!(split_statements("DELIMITER //\nSELECT 1; DELETE FROM t //", Engine::MySql), ["SELECT 1", "DELETE FROM t"]);
        // Not a command: inside a statement, a string or a comment.
        let column = "SELECT\n delimiter\nFROM t";
        assert_eq!(split_statements(column, Engine::MySql), [column]);
        assert_eq!(split_statements("/*\nDELIMITER //\n*/ SELECT 1; SELECT 2", Engine::MySql).len(), 2);
        // Only MySQL and MariaDB have it.
        assert_eq!(split_statements("DELIMITER //\nSELECT 1; SELECT 2", Engine::Postgres).len(), 2);
        assert_eq!(delimiter_at("DELIMITER //\n", 13, Engine::Postgres), None);
    }

    #[test]
    fn a_mysql_executable_comment_is_a_statement() {
        let src = "/*!50000 DELETE FROM t */; /* note */ SELECT 1; /*M!100100 SET x = 1 */";
        assert_eq!(split_statements(src, Engine::MySql), ["/*!50000 DELETE FROM t */", "SELECT 1", "/*M!100100 SET x = 1 */"]);
        assert_eq!(split_statements("/*!50000 DELETE FROM t */", Engine::Postgres), Vec::<String>::new());
    }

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
        // Stopped midway (KILL QUERY), MySQL and MariaDB may have saved it.
        assert!(!failed_commit_rolled_back(Engine::MySql, "ERROR 1317 (70100): Query execution was interrupted"));
    }

    #[test]
    fn an_error_that_may_be_the_commit_own_proves_nothing() {
        // 1213 and 3100 too: for a statement that commits by itself.
        for code in ["1180", "1205", "1213", "1317", "3024", "3100", "1969"] {
            assert!(commit_unproven(Engine::MySql, &format!("ERROR {code} (HY000): x")), "{code}");
        }
        for code in ["00060", "02049", "02051", "02052", "02054", "12008", "12048"] {
            assert!(commit_unproven(Engine::Oracle, &format!("ORA-{code}: x")), "{code}");
        }
        // Said outright: rolled back (an ordinary statement, a COMMIT).
        assert!(server_rolled_back(Engine::MySql, "ERROR 1213 (40001): x"));
        assert!(failed_commit_rolled_back(Engine::MySql, "ERROR 3100 (HY000): x"));
        assert!(failed_commit_rolled_back(Engine::Oracle, "ORA-02050: transaction 1.2.3 rolled back"));
        // The statement's own errors prove the commit before it went through.
        for (engine, own) in [(Engine::MySql, "ERROR 1050 (42S01): Table 't' already exists"), (Engine::Oracle, "ORA-00955: name is already used")] {
            assert!(!commit_unproven(engine, own) && !failed_commit_rolled_back(engine, own) && !server_rolled_back(engine, own), "{own}");
        }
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

    /// A CTE's verb is its main statement's (messages say "DELETE affected
    /// 0 rows", a zero-row CTE write is not read as a result set), and the
    /// statement stays classified as a write.
    #[test]
    fn first_keyword_reads_past_a_cte() {
        let cases = [
            ("WITH x AS (SELECT 1) DELETE FROM t WHERE id IN (SELECT * FROM x)", "DELETE"),
            ("with recursive r(n) as (select 1 union all select n + 1 from r where n < 3) select * from r", "SELECT"),
            ("WITH a AS (SELECT (1 + (2 * 3)) AS v), b AS (SELECT \"select\", ')' FROM \"Order\") UPDATE t SET v = 1", "UPDATE"),
            ("WITH a AS MATERIALIZED (SELECT 1) INSERT INTO t SELECT * FROM a", "INSERT"),
            ("WITH d AS (DELETE FROM t RETURNING *) SELECT count(*) FROM d", "SELECT"),
            ("/* lead */ WITH x AS (SELECT 1) DELETE FROM t", "DELETE"),
            // MySQL backticks, an Oracle CTE with a column list and MERGE.
            ("WITH `a)b` AS (SELECT 1 AS `x(`) DELETE FROM t", "DELETE"),
            ("WITH s (id, v) AS (SELECT id, v FROM src) SELECT * FROM s", "SELECT"),
            ("WITH s AS (SELECT 1 AS id FROM dual) MERGE INTO t USING s ON (t.id = s.id) WHEN MATCHED THEN UPDATE SET v = 1", "MERGE"),
            // Not a CTE: unchanged.
            ("select 1", "SELECT"),
            ("  (select 1)", "SELECT"),
            ("", ""),
        ];
        for (sql, want) in cases {
            assert_eq!(first_keyword(sql), want, "{sql}");
        }
        for e in [Engine::Postgres, Engine::MySql, Engine::Oracle] {
            let write = "WITH x AS (SELECT 1 AS id) DELETE FROM t WHERE id IN (SELECT id FROM x)";
            assert_eq!(e.dialect().classify(write), crate::StatementClass::Write, "{e:?}");
            assert_eq!(e.dialect().classify("WITH x AS (SELECT 1 AS id) SELECT * FROM x"), crate::StatementClass::Read, "{e:?}");
        }
        assert!(!crate::returns_rows("WITH x AS (SELECT 1) DELETE FROM t"));
        assert!(crate::returns_rows("WITH x AS (SELECT 1) SELECT * FROM x"));
    }

    /// Module sweep: quoting and comment forms each engine's splitter must
    /// see through, so a `;` inside them never ends a statement.
    #[test]
    fn splitting_edge_cases() {
        use Engine::{MySql as My, Oracle as Ora, Postgres as Pg};
        let cases: &[(Engine, &str, &[&str])] = &[
            // Block comments (PostgreSQL nests them); a trailing one is not
            // part of the statement.
            (Pg, "select 1 /* a; b */; select 2", &["select 1", "select 2"]),
            (Pg, "select 1 /* a /* b; */ c; */; select 2", &["select 1", "select 2"]),
            (Pg, "select /* a; */ 1; select 2", &["select /* a; */ 1", "select 2"]),
            // Escape strings and tagged dollar quotes.
            (Pg, "select E'it\\'s; x'; select 2", &["select E'it\\'s; x'", "select 2"]),
            (Pg, "do $fn$ begin perform 1; end $fn$; select 2", &["do $fn$ begin perform 1; end $fn$", "select 2"]),
            (Pg, "select $a$ $b$; $a$; select 2", &["select $a$ $b$; $a$", "select 2"]),
            // Quoted identifiers.
            (Pg, "select 1 as \"a;b\"; select 2", &["select 1 as \"a;b\"", "select 2"]),
            // Empty statements and a trailing comment are dropped.
            (Pg, ";;select 1;; -- done", &["select 1"]),
            // MySQL: backslash escapes in strings, double-quoted strings.
            (My, "select 'a\\';b'; select 2", &["select 'a\\';b'", "select 2"]),
            (My, "select \"x;y\"; select 2", &["select \"x;y\"", "select 2"]),
            (My, "select /* a; */ 1; select 2", &["select /* a; */ 1", "select 2"]),
            // MySQL and Oracle comments don't nest: the first `*/` ends one.
            (My, "select 1 /* a /* b; */; select 2", &["select 1", "select 2"]),
            (Ora, "select 1 from dual /* a /* b; */; select 2 from dual", &["select 1 from dual", "select 2 from dual"]),
            // Oracle: q-quotes; a division is not the `/` that ends a unit.
            (Ora, "select q'[a;b]' from dual; select 2 from dual", &["select q'[a;b]' from dual", "select 2 from dual"]),
            (Ora, "select 4 / 2 from dual; select 2 from dual", &["select 4 / 2 from dual", "select 2 from dual"]),
            (Ora, "declare\n  n number;\nbegin\n  n := 1;\nend;\n/\n", &["declare\n  n number;\nbegin\n  n := 1;\nend;"]),
            (
                Ora,
                "create or replace trigger t before insert on x for each row\nbegin\n  :new.a := 1;\nend;\n/\nselect 1 from dual",
                &["create or replace trigger t before insert on x for each row\nbegin\n  :new.a := 1;\nend;", "select 1 from dual"],
            ),
        ];
        let bad: Vec<String> = cases
            .iter()
            .filter_map(|(e, src, want)| {
                let got = split_statements(src, *e);
                (got != *want).then(|| format!("{e:?} {src:?}: got {got:?}"))
            })
            .collect();
        assert!(bad.is_empty(), "splitting:\n{}", bad.join("\n"));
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
