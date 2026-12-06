//! The tables a query names (phase 11d: "Often used tables"), read with the
//! SQL lexer: what follows FROM, JOIN, UPDATE and INSERT/MERGE/REPLACE INTO,
//! comma lists after FROM included. Subqueries are looked into; a FROM inside
//! a function call (`EXTRACT(YEAR FROM d)`, `TRIM(x FROM y)`) is not a table.

use std::collections::HashMap;

use super::OftenUsed;
use crate::sql::{self, LexRules, TokenKind};

/// Words that can follow FROM or JOIN without naming a table.
const NOT_A_NAME: &[&str] = &[
    "SELECT", "WHERE", "SET", "VALUES", "ON", "USING", "GROUP", "ORDER", "HAVING", "LIMIT", "UNION", "WITH", "AS", "DUAL", "JOIN",
    "LEFT", "RIGHT", "INNER", "OUTER", "CROSS", "NATURAL", "FULL", "UNNEST", "GENERATE_SERIES", "TABLE",
];
/// Words between the keyword and the name, skipped.
const PREFIXES: &[&str] = &["ONLY", "LATERAL", "IGNORE", "LOW_PRIORITY"];

/// The name inside a quoted identifier token (`"Line Items"`, `` `orders` ``,
/// `[x]`); `None` when it is empty or its closing quote is missing (a
/// statement cut off inside a name, kept as typed in History), which would
/// otherwise slice past the token.
pub(crate) fn quoted_name(t: &str) -> Option<&str> {
    let close = match t.chars().next()? {
        '"' => '"',
        '`' => '`',
        '[' => ']',
        _ => return None,
    };
    let inner = t.get(1..)?.strip_suffix(close)?;
    (!inner.is_empty()).then_some(inner)
}

/// `(schema, table)` for every table `sql` names, in order, each once
/// (compared without case). Quotes are removed; the name is as written.
pub fn tables_used(sql: &str) -> Vec<(Option<String>, String)> {
    let rules = LexRules::hint(sql);
    let tokens: Vec<sql::Token> =
        sql::lex(sql, rules).into_iter().filter(|t| !matches!(t.kind, TokenKind::Whitespace | TokenKind::Comment)).collect();
    let text = |i: usize| &sql[tokens[i].start..tokens[i].end];
    let upper = |i: usize| text(i).to_ascii_uppercase();
    let is_word = |i: usize| matches!(tokens[i].kind, TokenKind::Ident | TokenKind::QuotedIdent | TokenKind::Keyword | TokenKind::Type | TokenKind::Function);
    let name_at = |i: usize| -> Option<String> {
        if i >= tokens.len() || !is_word(i) {
            return None;
        }
        let t = text(i);
        if tokens[i].kind == TokenKind::QuotedIdent {
            return quoted_name(t).map(str::to_string);
        }
        if NOT_A_NAME.contains(&upper(i).as_str()) {
            return None;
        }
        Some(t.to_string())
    };
    // For each open parenthesis: whether it is a function call's.
    let mut parens: Vec<bool> = Vec::new();
    let mut out: Vec<(Option<String>, String)> = Vec::new();
    let push = |schema: Option<String>, table: String, out: &mut Vec<(Option<String>, String)>| {
        let same = |(s, t): &(Option<String>, String)| {
            t.eq_ignore_ascii_case(&table) && s.as_deref().map(str::to_lowercase) == schema.as_deref().map(str::to_lowercase)
        };
        if !out.iter().any(same) {
            out.push((schema, table));
        }
    };
    let mut i = 0;
    while i < tokens.len() {
        let t = text(i);
        if t == "(" {
            let call = i > 0 && matches!(tokens[i - 1].kind, TokenKind::Function | TokenKind::Ident);
            parens.push(call);
            i += 1;
            continue;
        }
        if t == ")" {
            parens.pop();
            i += 1;
            continue;
        }
        let word = upper(i);
        let starts = match word.as_str() {
            "FROM" => !parens.last().copied().unwrap_or(false),
            "JOIN" | "UPDATE" => true,
            "INTO" => (1..=3).any(|back| i >= back && matches!(upper(i - back).as_str(), "INSERT" | "MERGE" | "REPLACE")),
            _ => false,
        };
        if !starts {
            i += 1;
            continue;
        }
        let list = word == "FROM";
        let mut j = i + 1;
        loop {
            while j < tokens.len() && PREFIXES.contains(&upper(j).as_str()) {
                j += 1;
            }
            // A qualified name: a.b.c (the last two parts count).
            let Some(first) = name_at(j) else { break };
            let mut parts = vec![first];
            j += 1;
            while j + 1 < tokens.len() && text(j) == "." {
                match name_at(j + 1) {
                    Some(p) => parts.push(p),
                    None => break,
                }
                j += 2;
            }
            // A function in FROM (`FROM generate_series(…)`) is not a table;
            // after INTO the parenthesis is the column list.
            if word != "INTO" && j < tokens.len() && text(j) == "(" {
                break;
            }
            let table = parts.pop().unwrap_or_default();
            let schema = parts.pop();
            push(schema, table, &mut out);
            if !list {
                break;
            }
            // An alias, then maybe a comma and the next table.
            if j < tokens.len() && upper(j) == "AS" {
                j += 2;
            } else if j < tokens.len() && matches!(tokens[j].kind, TokenKind::Ident | TokenKind::QuotedIdent) {
                j += 1;
            }
            if j < tokens.len() && text(j) == "," {
                j += 1;
                continue;
            }
            break;
        }
        i += 1;
    }
    out
}

/// Ranks the tables of `(query text, uses)` by uses, most first (then by
/// name), the first `limit`.
pub(crate) fn rank(queries: impl Iterator<Item = (String, u64)>, limit: usize) -> Vec<OftenUsed> {
    let mut by_name: HashMap<(Option<String>, String), OftenUsed> = HashMap::new();
    for (text, uses) in queries {
        if uses == 0 {
            continue;
        }
        for (schema, table) in tables_used(&text) {
            let k = (schema.as_deref().map(str::to_lowercase), table.to_lowercase());
            by_name.entry(k).or_insert_with(|| OftenUsed { schema, table, uses: 0 }).uses += uses;
        }
    }
    let mut out: Vec<OftenUsed> = by_name.into_values().collect();
    out.sort_by(|a, b| b.uses.cmp(&a.uses).then_with(|| a.table.to_lowercase().cmp(&b.table.to_lowercase())));
    out.truncate(limit);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(sql: &str) -> Vec<String> {
        tables_used(sql).into_iter().map(|(s, t)| s.map(|s| format!("{s}.{t}")).unwrap_or(t)).collect()
    }

    #[test]
    fn reads_the_tables_a_query_names() {
        assert_eq!(names("select * from orders o join customers c on c.id = o.customer_id"), ["orders", "customers"]);
        assert_eq!(names("SELECT a.x FROM shop.orders a, public.\"Line Items\" AS li, products"), ["shop.orders", "public.Line Items", "products"]);
        assert_eq!(names("update orders set x = 1 where id in (select id from returns)"), ["orders", "returns"]);
        assert_eq!(names("insert into audit (a) select a from orders"), ["audit", "orders"]);
        assert_eq!(names("delete from carts where created < now()"), ["carts"]);
        assert_eq!(names("select extract(year from placed_at), trim(both ' ' from name) from orders"), ["orders"]);
        assert_eq!(names("select * from (select * from orders) t"), ["orders"]);
        assert_eq!(names("select sysdate from dual"), Vec::<String>::new());
        assert_eq!(names("select * from generate_series(1, 3)"), Vec::<String>::new());
        assert_eq!(names("select * from Orders join ORDERS on true"), ["Orders"], "each table once");
        assert_eq!(names("select 1"), Vec::<String>::new());
        // A name whose closing quote is missing is no name (and no panic).
        assert_eq!(names("select * from orders join \""), ["orders"]);
        assert_eq!(names("select * from \"Open"), Vec::<String>::new());
        assert_eq!(names("select * from `"), Vec::<String>::new());
        assert_eq!(quoted_name("\"\""), None);
        assert_eq!(quoted_name("`a`"), Some("a"));
    }

    #[test]
    fn ranks_by_uses() {
        let q = vec![
            ("select * from orders".to_string(), 5),
            ("select * from orders join customers on true".to_string(), 2),
            ("select * from products".to_string(), 1),
            ("select * from never_run".to_string(), 0),
        ];
        let r = rank(q.into_iter(), 2);
        assert_eq!(r.iter().map(|u| (u.table.as_str(), u.uses)).collect::<Vec<_>>(), [("orders", 7), ("customers", 2)]);
    }
}
