//! The SQL of grid edits: one UPDATE, DELETE or INSERT per changed row,
//! with every value written as a literal typed by its column (see
//! [`super::literal`]), so the Review dialog shows exactly what runs.

use super::{TableRef, literal, quote_ident};
use crate::{Column, Engine};

/// One row's pending change. Key values are those of the row's key columns
/// as fetched (in the order of the key columns); column indexes are into the
/// result's columns.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RowChange {
    Update { key: Vec<Option<String>>, values: Vec<(usize, Option<String>)> },
    Delete { key: Vec<Option<String>> },
    /// The columns given; the others take their defaults.
    Insert { values: Vec<(usize, Option<String>)> },
}

impl RowChange {
    /// The statement's verb, for messages.
    pub fn verb(&self) -> &'static str {
        match self {
            Self::Update { .. } => "UPDATE",
            Self::Delete { .. } => "DELETE",
            Self::Insert { .. } => "INSERT",
        }
    }
}

/// The statements for `changes`, without terminators: updates first, then
/// deletes, then inserts, each in the order given. An INSERT lists its
/// columns on the first line and its values on the second.
pub fn edit_statements(
    engine: Engine,
    target: &TableRef,
    columns: &[Column],
    key_columns: &[usize],
    changes: &[RowChange],
) -> Vec<String> {
    let mut ordered: Vec<&RowChange> = Vec::with_capacity(changes.len());
    ordered.extend(changes.iter().filter(|c| matches!(c, RowChange::Update { .. })));
    ordered.extend(changes.iter().filter(|c| matches!(c, RowChange::Delete { .. })));
    ordered.extend(changes.iter().filter(|c| matches!(c, RowChange::Insert { .. })));
    ordered.into_iter().filter_map(|c| edit_statement(engine, target, columns, key_columns, c)).collect()
}

/// The order [`edit_statements`] runs `changes` in, as indexes into it.
pub fn edit_order(changes: &[RowChange]) -> Vec<usize> {
    let rank = |c: &RowChange| match c {
        RowChange::Update { .. } => 0,
        RowChange::Delete { .. } => 1,
        RowChange::Insert { .. } => 2,
    };
    let mut order: Vec<usize> = (0..changes.len()).collect();
    order.sort_by_key(|i| rank(&changes[*i]));
    order
}

/// One change as a statement; `None` for an update that sets nothing.
pub fn edit_statement(
    engine: Engine,
    target: &TableRef,
    columns: &[Column],
    key_columns: &[usize],
    change: &RowChange,
) -> Option<String> {
    let table = target.qualified(engine);
    let col = |i: usize| columns.get(i);
    let name = |i: usize| col(i).map(|c| quote_ident(&c.name, engine)).unwrap_or_default();
    let lit = |i: usize, v: Option<&str>| literal(engine, col(i).map(|c| c.type_name.as_str()).unwrap_or(""), v);
    let key_where = |key: &[Option<String>]| {
        key_columns
            .iter()
            .zip(key)
            .map(|(&i, v)| match v {
                Some(v) => format!("{} = {}", name(i), lit(i, Some(v))),
                None => format!("{} IS NULL", name(i)),
            })
            .collect::<Vec<_>>()
            .join(" AND ")
    };
    match change {
        RowChange::Update { key, values } => {
            if values.is_empty() {
                return None;
            }
            let sets: Vec<String> = values.iter().map(|(i, v)| format!("{} = {}", name(*i), lit(*i, v.as_deref()))).collect();
            Some(format!("UPDATE {table} SET {} WHERE {}", sets.join(", "), key_where(key)))
        }
        RowChange::Delete { key } => Some(format!("DELETE FROM {table} WHERE {}", key_where(key))),
        RowChange::Insert { values } if values.is_empty() => Some(match engine {
            Engine::Postgres => format!("INSERT INTO {table} DEFAULT VALUES"),
            Engine::MySql => format!("INSERT INTO {table} () VALUES ()"),
            Engine::Oracle => format!("INSERT INTO {table} ({}) VALUES (DEFAULT)", name(0)),
        }),
        RowChange::Insert { values } => {
            let names: Vec<String> = values.iter().map(|(i, _)| name(*i)).collect();
            let lits: Vec<String> = values.iter().map(|(i, v)| lit(*i, v.as_deref())).collect();
            Some(format!("INSERT INTO {table} ({})\nVALUES ({})", names.join(", "), lits.join(", ")))
        }
    }
}

/// The statements as one transaction, as the Review dialog shows it:
/// `BEGIN;` … `COMMIT;` (Oracle opens its transaction implicitly, so no BEGIN).
pub fn edit_script(engine: Engine, statements: &[String]) -> String {
    let mut out = String::new();
    if engine != Engine::Oracle {
        out.push_str("BEGIN;\n");
    }
    for s in statements {
        out.push_str(s);
        out.push_str(";\n");
    }
    out.push_str("COMMIT;");
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn columns() -> Vec<Column> {
        vec![
            Column::new("id", "int8"),
            Column::new("customer_id", "int8"),
            Column::new("status", "text"),
            Column::new("total", "numeric(12,2)"),
            Column::new("placed_at", "timestamptz"),
        ]
    }

    #[test]
    fn the_board_review_sql() {
        let changes = vec![
            RowChange::Insert { values: vec![(1, Some("31677".into())), (2, Some("pending".into())), (3, Some("58.22".into()))] },
            RowChange::Delete { key: vec![Some("25".into())] },
            RowChange::Update { key: vec![Some("10".into())], values: vec![(2, Some("cancelled".into()))] },
        ];
        let stmts = edit_statements(Engine::Postgres, &TableRef::new("public", "orders"), &columns(), &[0], &changes);
        assert_eq!(
            edit_script(Engine::Postgres, &stmts),
            "BEGIN;\n\
             UPDATE public.orders SET status = 'cancelled' WHERE id = 10;\n\
             DELETE FROM public.orders WHERE id = 25;\n\
             INSERT INTO public.orders (customer_id, status, total)\nVALUES (31677, 'pending', 58.22);\n\
             COMMIT;"
        );
        assert_eq!(edit_order(&changes), [2, 1, 0]);
    }

    #[test]
    fn nulls_composite_keys_and_dialects() {
        let cols = columns();
        let t = TableRef::new("shop", "orders");
        let change = RowChange::Update { key: vec![Some("1".into()), None], values: vec![(2, None), (3, Some("1.5".into()))] };
        assert_eq!(
            edit_statement(Engine::MySql, &t, &cols, &[0, 4], &change).unwrap(),
            "UPDATE `shop`.`orders` SET `status` = NULL, `total` = 1.5 WHERE `id` = 1 AND `placed_at` IS NULL"
        );
        assert_eq!(
            edit_statement(Engine::MySql, &t, &cols, &[0], &RowChange::Insert { values: vec![] }).unwrap(),
            "INSERT INTO `shop`.`orders` () VALUES ()"
        );
        let ora = vec![Column::new("ID", "NUMBER"), Column::new("PLACED", "DATE")];
        let change = RowChange::Update { key: vec![Some("7".into())], values: vec![(1, Some("2026-11-30 19:21:56".into()))] };
        assert_eq!(
            edit_statement(Engine::Oracle, &TableRef::new("JNANA", "ORDERS"), &ora, &[0], &change).unwrap(),
            "UPDATE JNANA.ORDERS SET PLACED = TO_DATE('2026-11-30 19:21:56', 'YYYY-MM-DD HH24:MI:SS') WHERE ID = 7"
        );
        assert_eq!(edit_script(Engine::Oracle, &["DELETE FROM T WHERE ID = 1".into()]), "DELETE FROM T WHERE ID = 1;\nCOMMIT;");
        let empty = RowChange::Update { key: vec![Some("1".into())], values: vec![] };
        assert!(edit_statement(Engine::Postgres, &t, &cols, &[0], &empty).is_none());
    }
}
