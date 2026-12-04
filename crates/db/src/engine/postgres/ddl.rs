//! PostgreSQL's composed DDL (moved from `inspect.rs`): the server has no
//! `SHOW CREATE TABLE`, so Jnana writes it from the catalog.

use crate::engine::Dialect;

fn quote_ident(ident: &str) -> String {
    super::DIALECT.quote_ident(ident)
}

/// The PostgreSQL `confdeltype` code as SQL.
pub(crate) fn pg_fk_rule(code: &str) -> Option<&'static str> {
    Some(match code {
        "a" => "NO ACTION",
        "r" => "RESTRICT",
        "c" => "CASCADE",
        "n" => "SET NULL",
        "d" => "SET DEFAULT",
        _ => return None,
    })
}

/// Method and column list of a `pg_get_indexdef` result:
/// `CREATE INDEX i ON public.t USING btree (placed_at DESC) WHERE …` gives
/// `(Some("btree"), "placed_at DESC")`. Balanced parentheses, quotes kept.
pub(crate) fn pg_index_parts(indexdef: &str) -> (Option<String>, String) {
    let Some(using) = indexdef.find(" USING ") else { return (None, String::new()) };
    let rest = &indexdef[using + " USING ".len()..];
    let method_end = rest.find([' ', '(']).unwrap_or(rest.len());
    let method = rest[..method_end].to_string();
    let rest = &rest[method_end..];
    let Some(open) = rest.find('(') else { return (Some(method), String::new()) };
    (Some(method), balanced(&rest[open..]).unwrap_or_default())
}

/// The contents of the parenthesised group `s` starts with, or `None` when it
/// does not close.
fn balanced(s: &str) -> Option<String> {
    let mut depth = 0usize;
    let mut quote: Option<char> = None;
    for (i, c) in s.char_indices() {
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (Some(_), _) => {}
            (None, '\'' | '"') => quote = Some(c),
            (None, '(') => depth += 1,
            (None, ')') => {
                depth -= 1;
                if depth == 0 {
                    return Some(s[1..i].to_string());
                }
            }
            _ => {}
        }
    }
    None
}

/// A `pg_get_indexdef` statement laid out like the rest of the composed DDL:
/// the table on its own line, `USING btree` (the default) dropped.
pub(crate) fn pg_index_statement(indexdef: &str) -> String {
    let s = indexdef.trim().replacen(" USING btree ", " ", 1);
    let s = match s.find(" ON ") {
        Some(pos) => format!("{}\n  ON {}", &s[..pos], &s[pos + 4..]),
        None => s,
    };
    format!("{s};")
}

/// One column of a PostgreSQL table, as `CREATE TABLE` needs it.
#[derive(Debug, Clone, Default)]
pub(crate) struct PgColumnDef {
    pub name: String,
    /// `format_type` output.
    pub data_type: String,
    pub not_null: bool,
    pub default: Option<String>,
    /// `attidentity`: `a` (ALWAYS) or `d` (BY DEFAULT).
    pub identity: Option<char>,
    /// `attgenerated`: `s` (STORED) or `v` (VIRTUAL, PostgreSQL 18);
    /// `default` is then the generation expression.
    pub generated: Option<char>,
}

/// PostgreSQL has no single function for a table's DDL; this composes it the
/// way `pg_dump` lays it out: columns, then the constraints by name (from
/// `pg_get_constraintdef`), then the indexes that no constraint owns (from
/// `pg_get_indexdef`). `qualified` is the quoted `schema.table`.
pub(crate) fn compose_pg_create_table(
    qualified: &str,
    columns: &[PgColumnDef],
    constraints: &[(String, String)],
    indexes: &[String],
    partition_by: Option<&str>,
) -> String {
    let mut lines: Vec<String> = Vec::new();
    for c in columns {
        let mut line = format!("  {} {}", quote_ident(&c.name), c.data_type);
        if let Some(kind) = c.generated {
            if let Some(expr) = &c.default {
                let how = if kind == 'v' { "VIRTUAL" } else { "STORED" };
                line.push_str(&format!("\n    GENERATED ALWAYS AS ({expr}) {how}"));
            }
        } else if let Some(kind) = c.identity {
            let how = if kind == 'a' { "ALWAYS" } else { "BY DEFAULT" };
            line.push_str(&format!("\n    GENERATED {how} AS IDENTITY"));
        } else if let Some(default) = &c.default {
            line.push_str(&format!(" DEFAULT {default}"));
        }
        if c.not_null {
            line.push_str(" NOT NULL");
        }
        lines.push(line);
    }
    for (name, def) in constraints {
        let mut def = def.trim().to_string();
        if def.starts_with("FOREIGN KEY") {
            for needle in [" REFERENCES ", " ON DELETE ", " ON UPDATE "] {
                if let Some(pos) = def.find(needle) {
                    def.replace_range(pos..pos + 1, "\n    ");
                }
            }
        }
        lines.push(format!("  CONSTRAINT {}\n    {def}", quote_ident(name)));
    }
    let mut out = format!("CREATE TABLE {qualified} (\n{}\n)", lines.join(",\n"));
    if let Some(p) = partition_by {
        out.push_str(&format!("\nPARTITION BY {p}"));
    }
    out.push(';');
    for ix in indexes {
        out.push_str("\n\n");
        out.push_str(&pg_index_statement(ix));
    }
    out
}

/// A view's DDL from `pg_get_viewdef`.
pub(crate) fn compose_pg_view(qualified: &str, materialized: bool, body: &str) -> String {
    let kind = if materialized { "MATERIALIZED VIEW" } else { "VIEW" };
    let body = body.trim().trim_end_matches(';');
    format!("CREATE {kind} {qualified} AS\n{body};")
}

