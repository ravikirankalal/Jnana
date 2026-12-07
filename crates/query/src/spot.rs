//! Where the word at the caret goes in its statement (phase 13, E2), so the
//! suggestions offer what fits there: statement keywords at the start,
//! tables after FROM and JOIN, columns after SELECT, WHERE, ON and BY, the
//! keywords that can follow a table or an expression, nothing for an alias.
//! Pure: read from the text before the word being typed.

use jnana_db::Engine;
use jnana_db::sql::TokenKind;

/// The kind of place the caret is at.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Spot {
    /// The statement's first word.
    Start,
    /// A table name: after FROM, JOIN, UPDATE, INTO, or a comma in FROM.
    Table,
    /// A column or an expression: after SELECT, WHERE, AND, ON, BY, SET, an
    /// operator, an opening bracket or a comma.
    Column,
    /// After a table in FROM, JOIN, UPDATE or INTO: WHERE, JOIN, SET, …
    AfterTable,
    /// After a condition (WHERE, ON, HAVING, SET): AND, OR, ORDER BY, …
    AfterExpr,
    /// After an item of the select list: FROM, AS.
    AfterItem,
    /// After an item of GROUP BY or ORDER BY: DESC, LIMIT, …
    AfterOrderItem,
    /// An alias being named (after AS, or a table's initials after it).
    Alias,
    /// Right after a keyword that only these keywords follow (`DELETE` →
    /// `FROM`, `ORDER` → `BY`, `LEFT` → `JOIN`).
    Then(&'static [&'static str]),
    /// Anywhere else (values, numbers, unknown).
    Other,
}

/// The clause the caret is in, at its bracket depth.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Clause {
    Select,
    From,
    Where,
    On,
    GroupBy,
    OrderBy,
    Having,
    Set,
    Into,
    Values,
    Update,
    Limit,
    Other,
}

/// The place for a word starting at `word_start` in `stmt` (the statement
/// text, from its start), and the clause it is in.
pub fn spot(stmt: &str, word_start: usize, engine: Option<Engine>) -> (Spot, Clause) {
    let before = &stmt[..word_start.min(stmt.len())];
    let tokens: Vec<(TokenKind, &str)> = lex(before, engine)
        .into_iter()
        .filter(|t| !matches!(t.kind, TokenKind::Whitespace | TokenKind::Comment))
        .map(|t| (t.kind, &before[t.start..t.end]))
        .collect();
    if tokens.is_empty() {
        return (Spot::Start, Clause::Other);
    }
    // The clause at each depth; the caret's is the last one's.
    let mut clauses: Vec<Clause> = vec![Clause::Other];
    for (i, (kind, text)) in tokens.iter().enumerate() {
        match *text {
            // A VALUES list stays values inside its brackets.
            "(" => clauses.push(if clauses.last() == Some(&Clause::Values) { Clause::Values } else { Clause::Other }),
            ")" => {
                if clauses.len() > 1 {
                    clauses.pop();
                }
            }
            _ if matches!(kind, TokenKind::Keyword | TokenKind::Ident | TokenKind::Function) => {
                let up = text.to_ascii_uppercase();
                let next_by = tokens.get(i + 1).is_some_and(|(_, t)| t.eq_ignore_ascii_case("by"));
                let c = match up.as_str() {
                    "SELECT" => Some(Clause::Select),
                    "FROM" | "JOIN" | "USING" => Some(Clause::From),
                    "WHERE" => Some(Clause::Where),
                    "ON" => Some(Clause::On),
                    "GROUP" if next_by => Some(Clause::GroupBy),
                    "ORDER" if next_by => Some(Clause::OrderBy),
                    "HAVING" => Some(Clause::Having),
                    "SET" => Some(Clause::Set),
                    "INTO" => Some(Clause::Into),
                    "VALUES" => Some(Clause::Values),
                    "UPDATE" => Some(Clause::Update),
                    "LIMIT" | "OFFSET" | "FETCH" => Some(Clause::Limit),
                    _ => None,
                };
                if let (Some(c), Some(top)) = (c, clauses.last_mut()) {
                    *top = c;
                }
            }
            _ => {}
        }
    }
    let clause = *clauses.last().unwrap_or(&Clause::Other);
    let (kind, last) = tokens[tokens.len() - 1];
    let prev = tokens.len().checked_sub(2).map(|i| tokens[i]);
    let up = last.to_ascii_uppercase();
    let spot = match kind {
        TokenKind::Keyword | TokenKind::Type => match up.as_str() {
            "FROM" | "JOIN" | "UPDATE" | "INTO" | "TABLE" => Spot::Table,
            "SELECT" | "WHERE" | "AND" | "OR" | "ON" | "BY" | "HAVING" | "SET" | "NOT" | "DISTINCT" | "WHEN" | "THEN" | "ELSE"
            | "CASE" | "RETURNING" | "IN" | "LIKE" | "ILIKE" | "BETWEEN" | "IS" => Spot::Column,
            "AS" => Spot::Alias,
            "ASC" | "DESC" => Spot::AfterOrderItem,
            "DELETE" => Spot::Then(&["FROM"]),
            "INSERT" => Spot::Then(&["INTO"]),
            "GROUP" | "ORDER" => Spot::Then(&["BY"]),
            "LEFT" | "RIGHT" | "FULL" => Spot::Then(&["JOIN", "OUTER"]),
            "INNER" | "CROSS" | "OUTER" | "NATURAL" => Spot::Then(&["JOIN"]),
            "UNION" => Spot::Then(&["ALL", "SELECT"]),
            "NULLS" => Spot::Then(&["FIRST", "LAST"]),
            "NULL" | "TRUE" | "FALSE" | "END" | "CURRENT_DATE" | "CURRENT_TIMESTAMP" | "SYSDATE" | "SYSTIMESTAMP" | "ROWNUM" | "LEVEL"
            | "DUAL" => after_expr(clause),
            _ => Spot::Other,
        },
        TokenKind::Punct | TokenKind::Operator => match last {
            "," => match clause {
                Clause::From => Spot::Table,
                Clause::Values | Clause::Limit => Spot::Other,
                _ => Spot::Column,
            },
            "(" => match clause {
                Clause::Values => Spot::Other,
                _ => Spot::Column,
            },
            ")" => after_expr(clause),
            "*" if clause == Clause::Select && prev.is_none_or(|(k, t)| t == "," || (k == TokenKind::Keyword && t.eq_ignore_ascii_case("select"))) => {
                Spot::AfterItem
            }
            "*" if prev.is_some_and(|(_, t)| t == "(") => Spot::Other,
            _ => Spot::Column,
        },
        TokenKind::Ident | TokenKind::QuotedIdent | TokenKind::Function | TokenKind::Number | TokenKind::String | TokenKind::Param => {
            after_expr(clause)
        }
        _ => Spot::Other,
    };
    (spot, clause)
}

fn after_expr(clause: Clause) -> Spot {
    match clause {
        Clause::From | Clause::Update | Clause::Into => Spot::AfterTable,
        Clause::Select => Spot::AfterItem,
        Clause::Where | Clause::On | Clause::Having | Clause::Set => Spot::AfterExpr,
        Clause::GroupBy | Clause::OrderBy => Spot::AfterOrderItem,
        _ => Spot::Other,
    }
}

fn lex(src: &str, engine: Option<Engine>) -> Vec<jnana_db::sql::Token> {
    match engine {
        Some(engine) => jnana_db::sql::tokenize(src, engine),
        None => crate::logic::tokenize_unknown(src),
    }
}

/// The keywords that start a statement, most common first.
pub const START: &[&str] = &[
    "SELECT", "UPDATE", "INSERT", "DELETE", "WITH", "EXPLAIN", "CREATE", "ALTER", "DROP", "TRUNCATE", "BEGIN", "COMMIT", "ROLLBACK",
    "GRANT", "MERGE", "SHOW", "DESCRIBE",
];

/// The keywords that fit at `spot` in `clause`, most likely first; `None`:
/// any keyword (no rule for this place).
pub fn keywords(spot: Spot, clause: Clause, engine: Option<Engine>) -> Option<Vec<&'static str>> {
    let oracle = engine == Some(Engine::Oracle);
    let limit: &[&str] = if oracle { &["FETCH", "OFFSET"] } else { &["LIMIT", "OFFSET"] };
    let list: Vec<&str> = match spot {
        Spot::Start => START.to_vec(),
        Spot::Table => vec!["LATERAL"],
        Spot::Column => vec![
            "CASE", "DISTINCT", "NOT", "NULL", "EXISTS", "TRUE", "FALSE", "CAST", "INTERVAL", "CURRENT_DATE", "CURRENT_TIMESTAMP", "SELECT",
        ],
        Spot::AfterTable => match clause {
            Clause::Update => vec!["SET"],
            Clause::Into => vec!["VALUES", "SELECT"],
            _ => [&["WHERE", "JOIN", "LEFT", "INNER", "ON", "ORDER", "GROUP", "AS"][..], limit, &["RIGHT", "FULL", "CROSS", "UNION", "HAVING", "USING", "NATURAL"]]
                .concat(),
        },
        Spot::AfterExpr => match clause {
            Clause::On => vec!["AND", "OR", "WHERE", "JOIN", "LEFT", "INNER", "ORDER", "GROUP"],
            Clause::Set => vec!["WHERE", "RETURNING"],
            _ => [&["AND", "OR", "ORDER", "GROUP"][..], limit, &["IS", "IN", "NOT", "LIKE", "BETWEEN", "HAVING", "UNION", "RETURNING"]].concat(),
        },
        Spot::AfterItem => vec!["FROM", "AS", "OVER"],
        Spot::AfterOrderItem => match clause {
            Clause::GroupBy => [&["ORDER", "HAVING"][..], limit, &["UNION"]].concat(),
            _ => [&["DESC", "ASC"][..], limit, &["NULLS", "UNION"]].concat(),
        },
        Spot::Alias => Vec::new(),
        Spot::Then(list) => list.to_vec(),
        Spot::Other => return None,
    };
    let list = list.into_iter().filter(|k| !(*k == "ILIKE" && engine != Some(Engine::Postgres))).collect();
    Some(list)
}

/// Whether the next word at this place is all but certain, so it is
/// suggested even after a space: a keyword only some follow, SET after
/// `UPDATE t`, FROM after a select item.
pub fn next_is_known(spot: Spot, clause: Clause) -> bool {
    matches!(spot, Spot::Then(_) | Spot::AfterItem) || (spot == Spot::AfterTable && clause == Clause::Update)
}

/// A table's initials, `order_items` → `oi`, `customers` → `c`.
pub fn initials(table: &str) -> String {
    table.split('_').filter_map(|p| p.chars().next()).flat_map(char::to_lowercase).collect()
}

/// The singular of a table's name for `<singular>_id` columns:
/// `customers` → `customer`, `order_items` → `order_item`, `boxes` → `box`.
pub fn singular(table: &str) -> String {
    let t = table.to_lowercase();
    if let Some(s) = t.strip_suffix("ies") {
        format!("{s}y")
    } else if let Some(s) = t.strip_suffix("ses").or_else(|| t.strip_suffix("xes")) {
        format!("{s}{}", &t[s.len()..s.len() + 1])
    } else if let Some(s) = t.strip_suffix('s') {
        s.to_string()
    } else {
        t
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(stmt: &str) -> Spot {
        spot(stmt, stmt.len(), Some(Engine::Postgres)).0
    }

    #[test]
    fn places_in_a_statement() {
        assert_eq!(at(""), Spot::Start);
        assert_eq!(at("select "), Spot::Column);
        assert_eq!(at("select id, "), Spot::Column);
        assert_eq!(at("select id "), Spot::AfterItem);
        assert_eq!(at("select * "), Spot::AfterItem);
        assert_eq!(at("select count(*) "), Spot::AfterItem);
        assert_eq!(at("select * from "), Spot::Table);
        assert_eq!(at("select * from orders "), Spot::AfterTable);
        assert_eq!(at("select * from orders o join "), Spot::Table);
        assert_eq!(at("select * from orders o join customers c on "), Spot::Column);
        assert_eq!(at("select * from a, "), Spot::Table);
        assert_eq!(at("select * from orders where "), Spot::Column);
        assert_eq!(at("select * from orders where status = "), Spot::Column);
        assert_eq!(at("select * from orders where status = 'paid' "), Spot::AfterExpr);
        assert_eq!(at("select * from orders where status = 'paid' and "), Spot::Column);
        assert_eq!(at("select a from t group by a "), Spot::AfterOrderItem);
        assert_eq!(at("select a from t order by a desc "), Spot::AfterOrderItem);
        assert_eq!(at("update orders "), Spot::AfterTable);
        assert_eq!(at("update orders set "), Spot::Column);
        assert_eq!(at("insert into t (a, "), Spot::Column);
        assert_eq!(at("insert into t (a) values ("), Spot::Other);
        assert_eq!(at("select a as "), Spot::Alias);
        assert_eq!(at("delete "), Spot::Then(&["FROM"]));
        assert_eq!(at("select * from t order "), Spot::Then(&["BY"]));
        assert_eq!(at("select * from t left "), Spot::Then(&["JOIN", "OUTER"]));
        assert_eq!(at("select * from (select id from t where "), Spot::Column);
        assert_eq!(at("select * from (select id from t) x "), Spot::AfterTable);
    }

    #[test]
    fn keywords_that_fit() {
        let after = keywords(Spot::AfterTable, Clause::From, Some(Engine::Oracle)).unwrap();
        assert_eq!(after[0], "WHERE");
        assert!(after.contains(&"FETCH") && !after.contains(&"LIMIT"));
        assert_eq!(keywords(Spot::AfterTable, Clause::Update, None).unwrap(), ["SET"]);
        assert!(keywords(Spot::Other, Clause::Other, None).is_none());
        assert_eq!(keywords(Spot::Start, Clause::Other, None).unwrap()[0], "SELECT");
    }

    #[test]
    fn initials_and_singulars() {
        assert_eq!(initials("order_items"), "oi");
        assert_eq!(initials("CUSTOMERS"), "c");
        assert_eq!(singular("customers"), "customer");
        assert_eq!(singular("ORDER_ITEMS"), "order_item");
        assert_eq!(singular("categories"), "category");
        assert_eq!(singular("boxes"), "box");
        assert_eq!(singular("staff"), "staff");
    }
}
