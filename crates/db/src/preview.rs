//! What a write would touch (phase 10, board "Its write waits for your OK,
//! with a dry run"): for a single-table UPDATE or DELETE, the SELECT that
//! reads the rows it changes, and the columns its SET assigns. The dry run
//! runs that SELECT inside its own transaction, before the write, so the
//! card can say "Would update 3 rows in orders: 88102, 88140, 88177" and
//! "status pending → on_hold".
//!
//! Anything else (INSERT, MERGE, a WITH clause, UPDATE … FROM, a join,
//! several tables) has no preview: the card then shows the row count only.

use crate::Engine;
use crate::sql::{self, Token, TokenKind};

/// Rows the preview SELECT reads at most.
pub const PREVIEW_ROWS: usize = 50;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WritePreview {
    /// "update" or "delete".
    pub verb: &'static str,
    /// The table as written ("orders", "shop.orders").
    pub table: String,
    /// `SELECT * FROM table [alias] WHERE … ` with a row limit.
    pub select: String,
    /// What SET assigns, in order (UPDATE only).
    pub changes: Vec<Assignment>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Assignment {
    pub column: String,
    /// The value as written ("'on_hold'", "total * 1.1").
    pub value: String,
    /// A plain literal: the new value itself, unquoted ("on_hold", "42",
    /// "NULL"). `None` for an expression.
    pub literal: Option<String>,
}

/// The preview of `stmt` (one statement, without its terminator), or
/// `None` when it isn't a single-table UPDATE or DELETE.
pub fn write_preview(stmt: &str, engine: Engine) -> Option<WritePreview> {
    let stmt = stmt.trim().trim_end_matches(';').trim_end();
    let tokens: Vec<Token> = sql::lex(stmt, sql::LexRules::hint(stmt))
        .into_iter()
        .filter(|t| !matches!(t.kind, TokenKind::Whitespace | TokenKind::Comment))
        .collect();
    let text = |i: usize| &stmt[tokens[i].start..tokens[i].end];
    let upper = |i: usize| text(i).to_ascii_uppercase();
    let is_kw = |i: usize, w: &str| matches!(tokens[i].kind, TokenKind::Keyword | TokenKind::Ident) && text(i).eq_ignore_ascii_case(w);
    if tokens.is_empty() {
        return None;
    }
    let verb = match upper(0).as_str() {
        "UPDATE" => "update",
        "DELETE" => "delete",
        _ => return None,
    };
    // The table: after UPDATE, or after DELETE FROM.
    let mut i = 1;
    if verb == "delete" {
        if i >= tokens.len() || !is_kw(i, "FROM") {
            return None;
        }
        i += 1;
    }
    let (table, next) = name_at(&tokens, stmt, i)?;
    i = next;
    // An optional alias ([AS] a), then SET (update) or WHERE (delete).
    let target_end = i;
    let stop = if verb == "update" { "SET" } else { "WHERE" };
    while i < tokens.len() && !is_kw(i, stop) {
        // Anything but an alias here (a comma, JOIN, USING, ONLY…) has no
        // preview.
        let alias_ok = i < target_end + 2 && (is_kw(i, "AS") || matches!(tokens[i].kind, TokenKind::Ident | TokenKind::QuotedIdent));
        if !alias_ok {
            return None;
        }
        i += 1;
    }
    if i >= tokens.len() {
        return None;
    }
    // The table and its alias, as written, for the SELECT.
    let target_start = tokens[if verb == "delete" { 2 } else { 1 }].start;
    let target = stmt[target_start..tokens[i].start].trim();
    // UPDATE: the assignments, up to the top-level WHERE (or the end).
    let mut changes = Vec::new();
    let where_at = top_level(&tokens, stmt, i, &["WHERE"]);
    if verb == "update" {
        let set_end = where_at.unwrap_or(tokens.len());
        let end = top_level(&tokens, stmt, i + 1, &["FROM", "RETURNING", "ORDER", "LIMIT"]).map_or(set_end, |e| e.min(set_end));
        if top_level(&tokens, stmt, i + 1, &["FROM"]).is_some_and(|f| f < set_end) {
            return None; // UPDATE … FROM: rows come from a join.
        }
        let mut start = i + 1;
        let mut depth = 0i32;
        for j in i + 1..=end {
            let at_end = j == end;
            if !at_end {
                match text(j) {
                    "(" => depth += 1,
                    ")" => depth -= 1,
                    _ => {}
                }
            }
            if at_end || (depth == 0 && text(j) == ",") {
                if j > start {
                    changes.push(assignment(&tokens, stmt, start, j)?);
                }
                start = j + 1;
            }
        }
        if changes.is_empty() {
            return None;
        }
    }
    // The WHERE and what follows it (MySQL's ORDER BY / LIMIT stay; a
    // RETURNING goes).
    let tail = match where_at {
        Some(w) => {
            let end = top_level(&tokens, stmt, w, &["RETURNING"]).map_or(stmt.len(), |r| tokens[r].start);
            format!(" {}", stmt[tokens[w].start..end].trim())
        }
        None => String::new(),
    };
    let has_limit = where_at.is_some_and(|w| top_level(&tokens, stmt, w, &["LIMIT", "FETCH"]).is_some());
    let limit = if has_limit {
        String::new()
    } else {
        match engine {
            Engine::Oracle => format!(" FETCH FIRST {PREVIEW_ROWS} ROWS ONLY"),
            _ => format!(" LIMIT {PREVIEW_ROWS}"),
        }
    };
    let select = format!("SELECT * FROM {target}{tail}{limit}");
    Some(WritePreview { verb, table, select, changes })
}

/// A (possibly qualified, possibly quoted) name starting at token `i`:
/// the name as written and the token after it.
fn name_at(tokens: &[Token], stmt: &str, mut i: usize) -> Option<(String, usize)> {
    let named = |i: usize| i < tokens.len() && matches!(tokens[i].kind, TokenKind::Ident | TokenKind::QuotedIdent | TokenKind::Function | TokenKind::Keyword);
    if !named(i) {
        return None;
    }
    let start = tokens[i].start;
    i += 1;
    while i + 1 < tokens.len() && &stmt[tokens[i].start..tokens[i].end] == "." && named(i + 1) {
        i += 2;
    }
    Some((stmt[start..tokens[i - 1].end].to_string(), i))
}

/// The first token at or after `from`, outside parentheses, that is one
/// of `words`.
fn top_level(tokens: &[Token], stmt: &str, from: usize, words: &[&str]) -> Option<usize> {
    let mut depth = 0i32;
    for (j, t) in tokens.iter().enumerate().skip(from) {
        let w = &stmt[t.start..t.end];
        match w {
            "(" => depth += 1,
            ")" => depth -= 1,
            _ if depth == 0 && matches!(t.kind, TokenKind::Keyword | TokenKind::Ident) && words.iter().any(|k| w.eq_ignore_ascii_case(k)) => return Some(j),
            _ => {}
        }
    }
    None
}

/// `column = value` from tokens `start..end`.
fn assignment(tokens: &[Token], stmt: &str, start: usize, end: usize) -> Option<Assignment> {
    let eq = (start..end).find(|&j| &stmt[tokens[j].start..tokens[j].end] == "=")?;
    if eq == start || eq + 1 >= end {
        return None;
    }
    let column = stmt[tokens[start].start..tokens[eq - 1].end].trim().to_string();
    // A tuple, `(a, b) = (…)`, has no per-column preview.
    if column.starts_with('(') {
        return None;
    }
    let column = column.rsplit('.').next().unwrap_or(&column).to_string();
    let value = stmt[tokens[eq + 1].start..tokens[end - 1].end].trim().to_string();
    let literal = if eq + 2 == end {
        let t = tokens[eq + 1];
        let w = &stmt[t.start..t.end];
        match t.kind {
            TokenKind::String => Some(w.trim_start_matches(['N', 'n', 'E', 'e']).trim_matches('\'').replace("''", "'")),
            TokenKind::Number => Some(w.to_string()),
            _ if ["TRUE", "FALSE", "NULL"].iter().any(|k| w.eq_ignore_ascii_case(k)) => Some(w.to_ascii_uppercase()),
            _ => None,
        }
    } else if eq + 3 == end && &stmt[tokens[eq + 1].start..tokens[eq + 1].end] == "-" && tokens[eq + 2].kind == TokenKind::Number {
        Some(value.replace(' ', ""))
    } else {
        None
    };
    Some(Assignment { column: unquote(&column), value, literal })
}

fn unquote(ident: &str) -> String {
    let b = ident.as_bytes();
    if b.len() >= 2 && matches!((b[0], b[b.len() - 1]), (b'"', b'"') | (b'`', b'`') | (b'[', b']')) { ident[1..ident.len() - 1].to_string() } else { ident.to_string() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_update_previews_its_rows_and_its_changes() {
        let p = write_preview("UPDATE orders SET status = 'on_hold' WHERE customer_id = 4410 AND status = 'pending';", Engine::Postgres).unwrap();
        assert_eq!(p.verb, "update");
        assert_eq!(p.table, "orders");
        assert_eq!(p.select, "SELECT * FROM orders WHERE customer_id = 4410 AND status = 'pending' LIMIT 50");
        assert_eq!(p.changes, vec![Assignment { column: "status".into(), value: "'on_hold'".into(), literal: Some("on_hold".into()) }]);
    }

    #[test]
    fn several_assignments_aliases_and_expressions() {
        let p = write_preview("update shop.orders o set o.total = round(o.total * 1.1, 2), note = NULL where o.id in (1, 2)", Engine::MySql).unwrap();
        assert_eq!(p.table, "shop.orders");
        assert_eq!(p.select, "SELECT * FROM shop.orders o where o.id in (1, 2) LIMIT 50");
        assert_eq!(p.changes[0].column, "total");
        assert_eq!(p.changes[0].literal, None);
        assert_eq!(p.changes[1].literal.as_deref(), Some("NULL"));
    }

    #[test]
    fn a_delete_and_oracle_and_mysql_limits() {
        let p = write_preview("DELETE FROM customers WHERE id = 3", Engine::Oracle).unwrap();
        assert_eq!(p.verb, "delete");
        assert_eq!(p.select, "SELECT * FROM customers WHERE id = 3 FETCH FIRST 50 ROWS ONLY");
        assert!(p.changes.is_empty());
        let p = write_preview("DELETE FROM t WHERE a > 1 ORDER BY a LIMIT 10", Engine::MySql).unwrap();
        assert_eq!(p.select, "SELECT * FROM t WHERE a > 1 ORDER BY a LIMIT 10");
        let p = write_preview("update t set a = 1 where b = 2 returning *", Engine::Postgres).unwrap();
        assert_eq!(p.select, "SELECT * FROM t where b = 2 LIMIT 50");
    }

    #[test]
    fn no_preview_for_joins_inserts_and_ctes() {
        assert!(write_preview("UPDATE a SET x = b.x FROM b WHERE a.id = b.id", Engine::Postgres).is_none());
        assert!(write_preview("UPDATE a JOIN b ON a.id = b.id SET a.x = 1", Engine::MySql).is_none());
        assert!(write_preview("INSERT INTO t VALUES (1)", Engine::Postgres).is_none());
        assert!(write_preview("WITH x AS (SELECT 1) UPDATE t SET a = 1", Engine::Postgres).is_none());
        assert!(write_preview("DELETE FROM a, b WHERE a.id = 1", Engine::MySql).is_none());
    }
}
