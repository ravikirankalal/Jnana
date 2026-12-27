//! The columns a query names per table (completion's often used columns, and
//! Table details' Frequently used), read with the SQL lexer from the select
//! list, WHERE / HAVING, a join's ON, INSERT's column list, UPDATE's SET, and
//! GROUP BY / ORDER BY. `o.status` resolves through the FROM / JOIN / UPDATE
//! alias `o` to its table; a bare column counts for the table only when the
//! statement names exactly one table (with two or more it could belong to
//! either, and a wrong guess would rank a column under the wrong table).
//! `SELECT *` names no column.
//!
//! Not here: reading History's runs (`super`), which tables a query names
//! (`tables`).

use std::collections::HashMap;

use crate::sql::{self, LexRules, TokenKind};

/// Where in the statement a token sits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Region {
    /// Columns here count.
    Columns,
    /// Table names, ON conditions, LIMIT, VALUES …: nothing counts.
    Other,
}

/// Words that follow FROM / JOIN / UPDATE without naming a table, or end a
/// table's alias.
const NOT_A_NAME: &[&str] = &[
    "SELECT", "WHERE", "SET", "VALUES", "ON", "USING", "GROUP", "ORDER", "HAVING", "LIMIT", "UNION", "WITH", "AS", "JOIN", "LEFT",
    "RIGHT", "INNER", "OUTER", "CROSS", "NATURAL", "FULL", "LATERAL", "ONLY", "FETCH", "OFFSET", "FOR", "WINDOW", "RETURNING",
    "INTERSECT", "EXCEPT", "MINUS", "CONNECT", "START", "STRAIGHT_JOIN", "PARTITION", "SAMPLE", "TABLESAMPLE",
];

/// A name as written in a statement: without its quotes, and whether it had
/// them (a quoted name is taken exactly as it is).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Written {
    pub name: String,
    pub quoted: bool,
}

impl Written {
    /// Whether this is the catalog's `name`.
    pub fn is(&self, name: &str) -> bool {
        if self.quoted { self.name == name } else { self.name.to_lowercase() == name.to_lowercase() }
    }
}

/// A table a statement names.
#[derive(Debug, Clone)]
pub(crate) struct Named {
    pub schema: Option<Written>,
    pub table: Written,
}

/// `(table, column)` pairs `sql` names, each once (compared without case);
/// the table as written without schema or quotes, the column as written
/// without quotes.
pub fn columns_used(sql: &str) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    for (table, column) in columns_in(sql) {
        let (table, column) = (table.table.name, column);
        if !out.iter().any(|(t, c)| t.eq_ignore_ascii_case(&table) && c.eq_ignore_ascii_case(&column)) {
            out.push((table, column));
        }
    }
    out
}

/// [`columns_used`] with each table's schema and quoting.
pub(crate) fn columns_in(sql: &str) -> Vec<(Named, String)> {
    let rules = LexRules::hint(sql);
    let toks: Vec<sql::Token> =
        sql::lex(sql, rules).into_iter().filter(|t| !matches!(t.kind, TokenKind::Whitespace | TokenKind::Comment)).collect();
    let text = |i: usize| &sql[toks[i].start..toks[i].end];
    let upper = |i: usize| text(i).to_ascii_uppercase();
    // A quoted name whose closing quote is missing (a statement cut off in
    // History) is no name: `is_name` refuses it, so `unquote` never sees it.
    let unquote = |i: usize| -> String {
        let t = text(i);
        if toks[i].kind == TokenKind::QuotedIdent { super::tables::quoted_name(t).unwrap_or_default().to_string() } else { t.to_string() }
    };
    let is_name = |i: usize| {
        i < toks.len()
            && (toks[i].kind == TokenKind::Ident
                || (toks[i].kind == TokenKind::QuotedIdent && super::tables::quoted_name(text(i)).is_some())
                || (matches!(toks[i].kind, TokenKind::Keyword | TokenKind::Type) && !NOT_A_NAME.contains(&upper(i).as_str())))
    };

    let written = |i: usize| Written { name: unquote(i), quoted: toks[i].kind == TokenKind::QuotedIdent };

    // The tables named, and their names and aliases (lower-cased) → which.
    let mut tables: Vec<Named> = Vec::new();
    let mut alias: HashMap<String, usize> = HashMap::new();
    // Columns found, by table.
    let mut found: Vec<(usize, String)> = Vec::new();
    // For each open bracket: whether it is a function call's (`EXTRACT(YEAR
    // FROM d)` names no table).
    let mut calls: Vec<bool> = Vec::new();
    let mut i = 0;
    while i < toks.len() {
        match text(i) {
            "(" => calls.push(i > 0 && matches!(toks[i - 1].kind, TokenKind::Function | TokenKind::Ident)),
            ")" => {
                calls.pop();
            }
            _ => {}
        }
        let w = upper(i);
        let starts = match w.as_str() {
            "FROM" => !calls.last().copied().unwrap_or(false),
            "JOIN" => true,
            // Not `FOR UPDATE NOWAIT`, `ON DUPLICATE KEY UPDATE a = …`.
            "UPDATE" => !(i > 0 && matches!(upper(i - 1).as_str(), "FOR" | "KEY" | "ON")),
            "INTO" => i > 0 && matches!(upper(i - 1).as_str(), "INSERT" | "MERGE" | "REPLACE"),
            _ => false,
        };
        if !starts {
            i += 1;
            continue;
        }
        let list = w == "FROM";
        // The lexer calls a word before a parenthesis a function; after INTO
        // it is the table, and the parenthesis its column list.
        let names_table = |k: usize| is_name(k) || (w == "INTO" && k < toks.len() && toks[k].kind == TokenKind::Function);
        let mut j = i + 1;
        loop {
            while j < toks.len() && matches!(upper(j).as_str(), "ONLY" | "LATERAL") {
                j += 1;
            }
            if !names_table(j) {
                break;
            }
            let mut last = j;
            let mut schema = None;
            j += 1;
            while j + 1 < toks.len() && text(j) == "." && names_table(j + 1) {
                schema = Some(last);
                last = j + 1;
                j += 2;
            }
            // `FROM generate_series(…)`: a function, not a table.
            if j < toks.len() && text(j) == "(" && w != "INTO" {
                break;
            }
            let table = written(last);
            if table.name.eq_ignore_ascii_case("dual") {
                break;
            }
            let schema = schema.map(written);
            let same = |t: &Named| {
                t.table.name.eq_ignore_ascii_case(&table.name)
                    && t.schema.as_ref().map(|s| s.name.to_lowercase()) == schema.as_ref().map(|s| s.name.to_lowercase())
            };
            let at = tables.iter().position(same).unwrap_or_else(|| {
                tables.push(Named { schema: schema.clone(), table: table.clone() });
                tables.len() - 1
            });
            alias.insert(table.name.to_lowercase(), at);
            // An INSERT's column list is the table's.
            if w == "INTO" && j + 1 < toks.len() && text(j) == "(" && !matches!(upper(j + 1).as_str(), "SELECT" | "WITH") {
                let mut k = j + 1;
                while is_name(k) {
                    found.push((at, unquote(k)));
                    if k + 1 < toks.len() && text(k + 1) == "," {
                        k += 2;
                    } else {
                        break;
                    }
                }
            }
            // Its alias: `AS a` or a bare name that is not a clause word.
            if j < toks.len() && upper(j) == "AS" && is_name(j + 1) {
                alias.insert(unquote(j + 1).to_lowercase(), at);
                j += 2;
            } else if is_name(j) && matches!(toks[j].kind, TokenKind::Ident | TokenKind::QuotedIdent) {
                alias.insert(unquote(j).to_lowercase(), at);
                j += 1;
            }
            if list && j < toks.len() && text(j) == "," {
                j += 1;
                continue;
            }
            break;
        }
        i = j.max(i + 1);
    }
    let only = (tables.len() == 1).then_some(0);

    let mut push = |table: usize, column: String| {
        if !found.iter().any(|(t, c)| *t == table && c.eq_ignore_ascii_case(&column)) {
            found.push((table, column));
        }
    };
    let mut region = Region::Other;
    let mut stack: Vec<Region> = Vec::new();
    let mut i = 0;
    while i < toks.len() {
        let t = text(i);
        if t == "(" {
            stack.push(region);
            i += 1;
            continue;
        }
        if t == ")" {
            region = stack.pop().unwrap_or(Region::Other);
            i += 1;
            continue;
        }
        let w = upper(i);
        let next = |k: usize| if i + k < toks.len() { upper(i + k) } else { String::new() };
        let clause = match w.as_str() {
            "SELECT" | "WHERE" | "HAVING" => Some(Region::Columns),
            "SET" if !(i > 0 && upper(i - 1) == "CHARACTER") => Some(Region::Columns),
            "GROUP" | "ORDER" if next(1) == "BY" => {
                region = Region::Columns;
                i += 2;
                continue;
            }
            // A join's condition; not `ON DUPLICATE KEY`, `ON DELETE CASCADE`.
            "ON" if !matches!(next(1).as_str(), "DUPLICATE" | "DELETE" | "UPDATE" | "COMMIT") => Some(Region::Columns),
            "FROM" | "JOIN" | "ON" | "USING" | "LIMIT" | "OFFSET" | "FETCH" | "VALUES" | "RETURNING" | "UNION" | "INTERSECT"
            | "EXCEPT" | "MINUS" | "INTO" | "UPDATE" | "WINDOW" | "FOR" | "CONNECT" | "START" | "PARTITION" => Some(Region::Other),
            _ => None,
        };
        if let Some(r) = clause {
            region = r;
            i += 1;
            continue;
        }
        if region != Region::Columns || !is_name(i) {
            i += 1;
            continue;
        }
        let prev = i.checked_sub(1).map(text).unwrap_or("");
        // An alias (`AS x`), a type after `::`, or a part after a dot is not
        // a column here.
        if prev.eq_ignore_ascii_case("AS") || prev == "::" || prev == ":" || prev == "." {
            i += 1;
            continue;
        }
        // `q.col`, `s.t.col`: the qualifier before the last dot names the table.
        let mut last = i;
        let mut parts = vec![i];
        while last + 2 < toks.len() && text(last + 1) == "." && is_name(last + 2) {
            last += 2;
            parts.push(last);
        }
        let after = last + 1;
        // A function call, or `t.*`.
        if after < toks.len() && (text(after) == "(" || text(after) == ".") {
            i = after;
            continue;
        }
        if parts.len() >= 2 {
            let qual = unquote(parts[parts.len() - 2]).to_lowercase();
            if let Some(&table) = alias.get(&qual) {
                push(table, unquote(last));
            }
        } else if toks[i].kind != TokenKind::Keyword || matches!(w.as_str(), "KEY" | "LEVEL" | "USER") {
            // A bare word right after a value is that value's alias
            // (`select total amount`), not a column.
            let bare_alias = i > 0
                && (matches!(toks[i - 1].kind, TokenKind::Ident | TokenKind::QuotedIdent | TokenKind::Number | TokenKind::String)
                    || prev == ")");
            let table_name = alias.contains_key(&unquote(i).to_lowercase());
            if let Some(table) = only
                && !bare_alias
                && !table_name
            {
                push(table, unquote(i));
            }
        }
        i = after;
    }
    found.into_iter().map(|(at, column)| (tables[at].clone(), column)).collect()
}

/// Every table's columns from `(query text, uses)`, most used first (then
/// by name): table (lower-cased) → `(column, uses)`. A column's spelling is
/// its first, i.e. the most recent query's when the rows come newest first.
pub(crate) fn rank(queries: impl Iterator<Item = (String, u64)>) -> HashMap<String, Vec<(String, u32)>> {
    let mut by_table: HashMap<String, HashMap<String, (String, u64)>> = HashMap::new();
    for (text, uses) in queries {
        if uses == 0 {
            continue;
        }
        for (table, column) in columns_used(&text) {
            let e = by_table.entry(table.to_lowercase()).or_default().entry(column.to_lowercase()).or_insert_with(|| (column, 0));
            e.1 += uses;
        }
    }
    by_table
        .into_iter()
        .map(|(t, cols)| {
            let mut v: Vec<(String, u32)> = cols.into_values().map(|(c, n)| (c, n.min(u32::MAX as u64) as u32)).collect();
            v.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.to_lowercase().cmp(&b.0.to_lowercase())));
            (t, v)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cols(sql: &str) -> Vec<String> {
        columns_used(sql).into_iter().map(|(t, c)| format!("{t}.{c}")).collect()
    }

    #[test]
    fn one_table_counts_bare_columns() {
        assert_eq!(
            cols("select id, total from orders where status = 'paid' and total > 5 order by placed_at desc"),
            ["orders.id", "orders.total", "orders.status", "orders.placed_at"]
        );
        // Functions, aliases, literals and `*` are not columns.
        assert_eq!(cols("select count(*), sum(total) as revenue, upper(name) n from orders group by country"), [
            "orders.total",
            "orders.name",
            "orders.country"
        ]);
        assert_eq!(cols("select * from orders"), Vec::<String>::new());
    }

    #[test]
    fn aliases_resolve_to_their_tables() {
        assert_eq!(
            cols("select o.id, c.full_name from shop.orders o join customers as c on c.id = o.customer_id where o.status = 'paid' order by c.country"),
            ["orders.id", "customers.full_name", "customers.id", "orders.customer_id", "orders.status", "customers.country"]
        );
        // With two tables a bare column is not guessed.
        assert_eq!(cols("select id from orders, customers where orders.status = 'x'"), ["orders.status"]);
        // The table's own name qualifies too.
        assert_eq!(cols("select Orders.Total from Orders"), ["Orders.Total"]);
    }

    #[test]
    fn update_set_and_where() {
        assert_eq!(cols("update orders set status = 'closed', closed_at = now() where id = 5"), [
            "orders.status",
            "orders.closed_at",
            "orders.id"
        ]);
        assert_eq!(cols("update orders o set o.status = 'x' where o.id in (select order_id from refunds)"), [
            "orders.status",
            "orders.id"
        ]);
        // An insert's column list counts, its values don't.
        assert_eq!(cols("insert into audit (a, b) values (1, 2)"), ["audit.a", "audit.b"]);
        // `ON DUPLICATE KEY` is no join.
        assert_eq!(cols("insert into audit (a) values (1) on duplicate key update a = 2"), ["audit.a"]);
    }

    #[test]
    fn each_engine() {
        // MySQL backticks.
        assert_eq!(cols("select `o`.`total` from `orders` `o` where `o`.`status` = 'paid'"), ["orders.total", "orders.status"]);
        // PostgreSQL quoted names and casts.
        assert_eq!(cols("select \"Total\"::numeric from \"Orders\" where placed_at::date = current_date"), [
            "Orders.Total",
            "Orders.placed_at"
        ]);
        // Oracle upper case and dual.
        assert_eq!(cols("SELECT O.STATUS FROM ORDERS O WHERE O.TOTAL > 5 FETCH FIRST 5 ROWS ONLY"), ["ORDERS.STATUS", "ORDERS.TOTAL"]);
        assert_eq!(cols("select sysdate from dual"), Vec::<String>::new());
    }

    #[test]
    fn an_unclosed_quoted_name_is_skipped() {
        // History keeps statements as typed, cut off inside a name too.
        assert_eq!(cols("select status from orders where \""), ["orders.status"]);
        assert_eq!(cols("select o.total from orders o where o.\""), ["orders.total"]);
        assert_eq!(cols("select `"), Vec::<String>::new());
        assert_eq!(cols("select * from \"Ord"), Vec::<String>::new());
        assert_eq!(cols("\""), Vec::<String>::new());
        let r = rank(vec![("select a from t where \"".to_string(), 1), ("select b from t".to_string(), 1)].into_iter());
        assert_eq!(r["t"], vec![("a".to_string(), 1), ("b".to_string(), 1)], "the other rows still rank");
    }

    #[test]
    fn ranks_by_uses_with_the_first_spelling() {
        let q = vec![
            ("select Status from orders".to_string(), 3),
            ("select status, total from orders".to_string(), 2),
            ("select o.total from orders o join customers c on c.id = o.cid where c.country = 'DE'".to_string(), 1),
            ("select never from orders".to_string(), 0),
        ];
        let r = rank(q.into_iter());
        assert_eq!(r["orders"], vec![("Status".to_string(), 5), ("total".to_string(), 3), ("cid".to_string(), 1)]);
        assert_eq!(r["customers"], vec![("country".to_string(), 1), ("id".to_string(), 1)]);
    }
}
