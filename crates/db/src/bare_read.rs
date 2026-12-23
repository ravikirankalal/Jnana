//! Whether a read calls nothing that could write, judged from its text alone,
//! so the gate can send it without a transaction around it
//! ([`crate::gate::guard`]).
//!
//! Not here: what is a read or a write (`safety`), the wrapping itself
//! (`gate`), highlighting and completion's function list (`sql::FUNCTIONS`:
//! it may grow with names that write, so it is not reused here).
//!
//! The rule errs towards wrapping: a statement is bare only when it starts as
//! a read and everything written before a "(" is a keyword or a listed
//! built-in (unquoted, unqualified or `pg_catalog.`-qualified on
//! PostgreSQL). Known gap: what the text does not show, such as a view (or an
//! operator, a type's cast, column notation, a function shadowing a built-in's
//! name) that hides a writing function. PostgreSQL commits that write; MySQL's
//! closing ROLLBACK takes it back (non-transactional tables and sequences
//! aside).

use crate::Engine;
use crate::sql::{Token, TokenKind, tokenize};

/// First words of a statement that only reads.
const STARTS: [&str; 8] = ["SELECT", "WITH", "VALUES", "TABLE", "SHOW", "DESCRIBE", "DESC", "EXPLAIN"];

/// Keywords a "(" may follow without being a call.
const KEYWORDS: &[&str] = &[
    "ALL", "AND", "ANY", "ARRAY", "AS", "BETWEEN", "BY", "CASE", "CUBE", "DISTINCT", "ELSE", "EXCEPT", "EXISTS",
    "EXPLAIN", "FILTER", "FROM", "GROUP", "HAVING", "ILIKE", "IN", "INTERSECT", "IS", "JOIN", "LATERAL", "LIKE",
    "LIMIT", "MATERIALIZED", "NOT", "OFFSET", "ON", "OR", "OVER", "RECURSIVE", "ROLLUP", "ROW", "SELECT", "SETS",
    "SOME", "THEN", "TOP", "UNION", "USING", "VALUES", "WHEN", "WHERE", "WITH",
];

/// Built-in functions known not to write (and type names, as in a cast's
/// `varchar(10)`). Sequence, large-object, signal, lock and remote functions
/// (`nextval`, `setval`, `lo_*`, `pg_terminate_backend`, `dblink`,
/// `set_config`, `get_lock`) are left out, as is every name not listed.
const FUNCTIONS: &[&str] = &[
    // Aggregates and windows.
    "ARRAY_AGG", "AVG", "BIT_AND", "BIT_OR", "BOOL_AND", "BOOL_OR", "COUNT", "CUME_DIST", "DENSE_RANK", "EVERY",
    "FIRST_VALUE", "GROUP_CONCAT", "JSONB_AGG", "JSONB_OBJECT_AGG", "JSON_AGG", "JSON_ARRAYAGG", "JSON_OBJECTAGG",
    "JSON_OBJECT_AGG", "LAG", "LAST_VALUE", "LEAD", "LISTAGG", "MAX", "MIN", "MODE", "NTH_VALUE", "NTILE",
    "PERCENTILE_CONT", "PERCENTILE_DISC", "PERCENT_RANK", "RANK", "ROW_NUMBER", "STDDEV", "STDDEV_POP",
    "STDDEV_SAMP", "STRING_AGG", "SUM", "VARIANCE", "VAR_POP", "VAR_SAMP",
    // Conditions and nulls.
    "COALESCE", "DECODE", "GREATEST", "IF", "IFNULL", "ISNULL", "LEAST", "NULLIF", "NVL", "NVL2",
    // Strings.
    "ASCII", "BTRIM", "CHAR_LENGTH", "CHARACTER_LENGTH", "CHR", "CONCAT", "CONCAT_WS", "ENCODE", "FORMAT", "HEX",
    "INITCAP", "INSTR", "LEFT", "LENGTH", "LOCATE", "LOWER", "LPAD", "LTRIM", "MD5", "OCTET_LENGTH", "OVERLAY",
    "POSITION", "QUOTE_IDENT", "QUOTE_LITERAL", "REGEXP_LIKE", "REGEXP_MATCHES", "REGEXP_REPLACE",
    "REGEXP_SUBSTR", "REPEAT", "REPLACE", "REVERSE", "RIGHT", "RPAD", "RTRIM", "SPLIT_PART", "STARTS_WITH",
    "STRING_TO_ARRAY", "STRPOS", "SUBSTR", "SUBSTRING", "TO_HEX", "TRANSLATE", "TRIM", "UNHEX", "UPPER",
    "ARRAY_TO_STRING",
    // Numbers.
    "ABS", "CEIL", "CEILING", "EXP", "FLOOR", "LN", "LOG", "MOD", "POWER", "RAND", "RANDOM", "ROUND", "SIGN",
    "SQRT", "TRUNC", "TRUNCATE",
    // Dates and times.
    "AGE", "CLOCK_TIMESTAMP", "CURDATE", "CURRENT_DATE", "CURRENT_TIME", "CURRENT_TIMESTAMP", "CURTIME", "DATE",
    "DATEDIFF", "DATE_ADD", "DATE_FORMAT", "DATE_PART", "DATE_SUB", "DATE_TRUNC", "DAY", "EXTRACT",
    "FROM_UNIXTIME", "HOUR", "LOCALTIME", "LOCALTIMESTAMP", "MAKE_DATE", "MINUTE", "MONTH", "NOW", "SECOND",
    "STATEMENT_TIMESTAMP", "STR_TO_DATE", "TIME", "TIMESTAMP", "TO_CHAR", "TO_DATE", "TO_NUMBER", "TO_TIMESTAMP",
    "UNIX_TIMESTAMP", "YEAR",
    // JSON, arrays, rows.
    "CARDINALITY", "ARRAY_LENGTH", "GENERATE_SERIES", "GEN_RANDOM_UUID", "UNNEST", "UUID", "JSONB_ARRAY_ELEMENTS",
    "JSONB_ARRAY_ELEMENTS_TEXT", "JSONB_ARRAY_LENGTH", "JSONB_BUILD_ARRAY", "JSONB_BUILD_OBJECT",
    "JSONB_EXTRACT_PATH_TEXT", "JSONB_PRETTY", "JSONB_SET", "JSONB_TYPEOF", "JSON_ARRAY", "JSON_ARRAY_ELEMENTS",
    "JSON_ARRAY_ELEMENTS_TEXT", "JSON_ARRAY_LENGTH", "JSON_BUILD_ARRAY", "JSON_BUILD_OBJECT", "JSON_CONTAINS",
    "JSON_EXTRACT", "JSON_EXTRACT_PATH_TEXT", "JSON_LENGTH", "JSON_OBJECT", "JSON_TYPEOF", "JSON_UNQUOTE",
    "JSON_VALUE", "ROW_TO_JSON", "TO_JSON", "TO_JSONB",
    // Casts and types.
    "BIGINT", "BINARY", "BIT", "BOOLEAN", "CAST", "CHAR", "CHARACTER", "CONVERT", "DECIMAL", "DOUBLE", "FLOAT",
    "INT", "INTEGER", "INTERVAL", "NUMERIC", "PRECISION", "REAL", "SIGNED", "SMALLINT", "TEXT", "UNSIGNED",
    "VARBINARY", "VARCHAR", "VARYING",
    // The server and catalog, for introspection.
    "COL_DESCRIPTION", "CONNECTION_ID", "CURRENT_DATABASE", "CURRENT_SCHEMA", "CURRENT_SETTING", "DATABASE",
    "FORMAT_TYPE", "OBJ_DESCRIPTION", "PG_BACKEND_PID", "PG_DATABASE_SIZE", "PG_GET_CONSTRAINTDEF",
    "PG_GET_INDEXDEF", "PG_GET_VIEWDEF", "PG_INDEXES_SIZE", "PG_RELATION_SIZE", "PG_SIZE_PRETTY", "PG_TABLE_SIZE",
    "PG_TOTAL_RELATION_SIZE", "SCHEMA", "TO_REGCLASS", "USER", "VERSION",
];

/// Whether `stmt` (one statement, classed as a read) calls nothing that could
/// write, as far as its text shows.
pub(crate) fn calls_nothing_that_writes(stmt: &str, engine: Engine) -> bool {
    let tokens: Vec<Token> = tokenize(stmt, engine).into_iter().filter(|t| t.kind != TokenKind::Whitespace).collect();
    let text = |t: &Token| &stmt[t.start..t.end];
    // A MySQL executable comment is code the other checks do not read.
    if tokens.iter().any(|t| t.kind == TokenKind::Comment && (text(t).starts_with("/*!") || text(t).starts_with("/*M!"))) {
        return false;
    }
    let sig: Vec<&Token> = tokens.iter().filter(|t| t.kind != TokenKind::Comment).collect();
    let word = |i: usize| {
        sig.get(i)
            .filter(|t| matches!(t.kind, TokenKind::Keyword | TokenKind::Ident | TokenKind::Function | TokenKind::Type))
            .map(|t| text(t).to_ascii_uppercase())
    };
    let is = |i: usize, s: &str| sig.get(i).is_some_and(|t| text(t) == s);
    let starts_as_read = is(0, "(") || word(0).is_some_and(|w| STARTS.contains(&w.as_str()));
    if !starts_as_read {
        return false;
    }
    for i in 0..sig.len() {
        // MariaDB's and Oracle mode's sequences write without a "(".
        match word(i).as_deref() {
            Some("NEXTVAL") => return false,
            Some("NEXT" | "PREVIOUS") if word(i + 1).as_deref() == Some("VALUE") => return false,
            _ => {}
        }
        if !is(i, "(") || i == 0 {
            continue;
        }
        let before = i - 1;
        if matches!(sig[before].kind, TokenKind::QuotedIdent | TokenKind::String) {
            return false;
        }
        let Some(name) = word(before) else { continue };
        let listed = FUNCTIONS.contains(&name.as_str());
        if before >= 1 && is(before - 1, ".") {
            let catalog = engine == Engine::Postgres
                && before >= 2
                && word(before - 2).as_deref() == Some("PG_CATALOG")
                && !(before >= 3 && is(before - 3, "."));
            if !(catalog && listed) {
                return false;
            }
        } else if !(listed || KEYWORDS.contains(&name.as_str())) {
            return false;
        }
    }
    true
}
