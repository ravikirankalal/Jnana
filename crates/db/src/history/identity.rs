//! A query's identity: its connection plus its normalised text (phase 7).
//!
//! Normalising collapses whitespace, removes comments (not MySQL executable
//! comments, which the server runs), lower-cases keywords and unquoted
//! identifiers, and removes a trailing `;`. Literals and quoted identifiers
//! are kept as written, so `WHERE id = 5` and `WHERE id = 6` are two queries.

use crate::Engine;
use crate::sql::{self, LexRules, TokenKind};

/// Normalises `sql` by `engine`'s lexical rules (see the module docs).
pub fn normalize(sql: &str, engine: Engine) -> String {
    normalize_by(sql, engine.dialect().lex_rules())
}

/// [`normalize`] by explicit rules (history imported without an engine
/// uses [`LexRules::hint`]).
pub(crate) fn normalize_by(src: &str, rules: &LexRules) -> String {
    let mut words: Vec<String> = norm_words(src, rules).into_iter().map(|w| w.text).collect();
    // A trailing `;` (or SQL*Plus `/` line) is not part of the query.
    while words.last().is_some_and(|w| w == ";" || w.trim() == "/") {
        words.pop();
    }
    words.join(" ")
}

/// One word of a normalised query, with where it sits in the source.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct NormWord {
    /// As normalised: keywords and unquoted identifiers lower-cased.
    pub text: String,
    pub kind: TokenKind,
    pub start: usize,
    pub end: usize,
}

/// The words [`normalize_by`] joins, with their source ranges (the
/// suggestions match typed text against History word by word, phase 13).
pub(crate) fn norm_words(src: &str, rules: &LexRules) -> Vec<NormWord> {
    let tokens = sql::lex(src, rules);
    let mut words = Vec::with_capacity(tokens.len());
    for t in &tokens {
        let text = &src[t.start..t.end];
        let norm = match t.kind {
            TokenKind::Whitespace => continue,
            TokenKind::Comment => {
                if rules.executable_comments && sql::is_executable_comment(text) {
                    text.to_string()
                } else {
                    continue;
                }
            }
            TokenKind::Keyword | TokenKind::Ident | TokenKind::Function | TokenKind::Type => text.to_lowercase(),
            _ => text.to_string(),
        };
        words.push(NormWord { text: norm, kind: t.kind, start: t.start, end: t.end });
    }
    words
}

/// The identity of a query on a connection: the first 16 bytes of the
/// SHA-256 of the connection id and the normalised text.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Default)]
pub struct QueryKey(pub [u8; 16]);

impl std::fmt::Debug for QueryKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "QueryKey({})", self.to_hex())
    }
}

impl QueryKey {
    /// The key of `sql` run on `connection` (an [`Engine`]'s rules).
    pub fn of(connection: uuid::Uuid, engine: Engine, sql: &str) -> Self {
        Self::of_normalized(connection, &normalize(sql, engine))
    }

    pub(crate) fn of_normalized(connection: uuid::Uuid, normalized: &str) -> Self {
        let mut ctx = ring::digest::Context::new(&ring::digest::SHA256);
        ctx.update(b"jnana-query-v1\0");
        ctx.update(connection.as_bytes());
        ctx.update(normalized.as_bytes());
        let digest = ctx.finish();
        let mut key = [0u8; 16];
        key.copy_from_slice(&digest.as_ref()[..16]);
        Self(key)
    }

    /// The key a query stored as `old` on `from` has after its connection's
    /// history moved to `to` ([`super::History::move_connection`], phase
    /// 15a): `text` normalised the way that made `old` (the engine's rules,
    /// else the guessed ones of an imported statement), else by the
    /// engine's. Any spelling of the query gives the same key.
    pub fn moved(text: &str, engine: Engine, from: uuid::Uuid, to: uuid::Uuid, old: QueryKey) -> QueryKey {
        let by_engine = normalize(text.trim(), engine);
        if Self::of_normalized(from, &by_engine) == old {
            return Self::of_normalized(to, &by_engine);
        }
        let by_hint = normalize_by(text.trim(), LexRules::hint(text));
        if Self::of_normalized(from, &by_hint) == old {
            return Self::of_normalized(to, &by_hint);
        }
        Self::of_normalized(to, &by_engine)
    }

    pub fn to_hex(&self) -> String {
        self.0.iter().map(|b| format!("{b:02x}")).collect()
    }

    pub fn from_hex(s: &str) -> Option<Self> {
        if s.len() != 32 || !s.is_ascii() {
            return None;
        }
        let mut key = [0u8; 16];
        for (i, b) in key.iter_mut().enumerate() {
            *b = u8::from_str_radix(&s[i * 2..i * 2 + 2], 16).ok()?;
        }
        Some(Self(key))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn whitespace_comments_case_and_semicolon() {
        let a = normalize("SELECT  *\n FROM Orders -- all of them\n WHERE id = 5;", Engine::Postgres);
        let b = normalize("select * /* x */ from orders where ID = 5", Engine::Postgres);
        assert_eq!(a, b);
        assert_eq!(a, "select * from orders where id = 5");
    }

    #[test]
    fn literals_and_quoted_identifiers_are_kept() {
        let pg = Engine::Postgres;
        assert_ne!(normalize("SELECT * FROM t WHERE id = 5", pg), normalize("SELECT * FROM t WHERE id = 6", pg));
        assert_ne!(normalize("SELECT * FROM t WHERE s = 'A'", pg), normalize("SELECT * FROM t WHERE s = 'a'", pg));
        assert_ne!(normalize("SELECT * FROM \"T\"", pg), normalize("SELECT * FROM \"t\"", pg));
        assert!(normalize("SELECT 'Hello  World'", pg).contains("'Hello  World'"));
    }

    #[test]
    fn mysql_comments_and_backticks() {
        let my = Engine::MySql;
        assert_eq!(normalize("SELECT 1 # note", my), normalize("select 1", my));
        assert_ne!(normalize("SELECT * FROM `Orders`", my), normalize("SELECT * FROM `orders`", my));
        // Executable comments are statement text.
        assert!(normalize("SELECT /*!40000 SQL_NO_CACHE */ 1", my).contains("/*!40000"));
    }

    #[test]
    fn keys_differ_by_connection_and_text() {
        let (a, b) = (uuid::Uuid::new_v4(), uuid::Uuid::new_v4());
        let pg = Engine::Postgres;
        assert_eq!(QueryKey::of(a, pg, "SELECT 1;"), QueryKey::of(a, pg, "select   1"));
        assert_ne!(QueryKey::of(a, pg, "SELECT 1"), QueryKey::of(b, pg, "SELECT 1"));
        assert_ne!(QueryKey::of(a, pg, "SELECT 1"), QueryKey::of(a, pg, "SELECT 2"));
        let k = QueryKey::of(a, pg, "SELECT 1");
        assert_eq!(QueryKey::from_hex(&k.to_hex()), Some(k));
        // A move to `b` gives the key the query has there, from any spelling.
        assert_eq!(QueryKey::moved("select   1;", pg, a, b, k), QueryKey::of(b, pg, "SELECT 1"));
        assert_eq!(QueryKey::from_hex("zz"), None);
    }
}
