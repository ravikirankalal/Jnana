//! Grid edits as a plan: one UPDATE, DELETE or INSERT per changed row, each
//! a [`BoundStatement`] with the engine's placeholders and its values sent
//! separately (decision D6 reversed for edits, phase 4 step 6.2). Each change of
//! the grid is a plan of its own, run as it is made; its literal form
//! ([`EditPlan::literal_script`]) is for copying only. Also the one SELECT
//! that reads the saved rows back by their keys ([`EditPlan::read_back`]);
//! on PostgreSQL an INSERT that leaves a key to the server returns it
//! (`RETURNING`), listed in Activity like the rest.
//!
//! Not here: running the plan and the read (`crate::user`: `edit_txn`,
//! `transactions`).

use super::TableRef;
use crate::bind::{Bind, BindError, BoundStatement};
use crate::engine::LiteralStyle;
use crate::{Column, Engine, ValueKind};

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

/// A column of the edited table: the grid's name and type, and the catalog's
/// base type when it is known (PostgreSQL casts its placeholders to it).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EditColumn {
    pub name: String,
    pub type_name: String,
    pub bind_type: Option<String>,
}

impl EditColumn {
    pub fn new(name: impl Into<String>, type_name: impl Into<String>, bind_type: Option<String>) -> Self {
        Self { name: name.into(), type_name: type_name.into(), bind_type }
    }
}

impl From<&Column> for EditColumn {
    fn from(c: &Column) -> Self {
        Self::new(c.name.clone(), c.type_name.clone(), None)
    }
}

/// One statement of a plan.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EditStep {
    /// Index into the changes given to [`edit_plan`] (a batched DELETE: its
    /// first).
    pub change: usize,
    /// The rows the statement must change: 1, or a batched DELETE's keys.
    pub rows: usize,
    pub verb: &'static str,
    pub statement: BoundStatement,
    /// The row's key once the statement has run, in the order of the key
    /// columns: `None` where the server makes the value. Empty for a DELETE.
    pub row_key: Vec<Option<Bind>>,
}

/// The statements of a set of grid edits, in the order they run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EditPlan {
    pub engine: Engine,
    pub target: TableRef,
    pub steps: Vec<EditStep>,
    /// The key columns as binds with no value, for a key the server makes.
    pub key_columns: Vec<Bind>,
}

/// The order a plan runs `changes` in, as indexes into it: updates first,
/// then deletes, then inserts, each in the order given.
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

/// The most keys one DELETE takes (Oracle's limit for an IN list).
pub const DELETE_BATCH: usize = 1000;

/// The plan for `changes`: updates, then deletes, then inserts; an update
/// that sets nothing is skipped. Two or more deletes go by key in statements
/// of up to [`DELETE_BATCH`] rows, except where a key is matched by its shown
/// text ([`by_shown_text`]). A value the engine can't bind is an error before
/// anything is sent.
pub fn edit_plan(
    engine: Engine,
    target: &TableRef,
    columns: &[EditColumn],
    key_columns: &[usize],
    changes: &[RowChange],
) -> Result<EditPlan, BindError> {
    let mut steps = Vec::with_capacity(changes.len());
    let order = edit_order(changes);
    let deletes: Vec<usize> = order.iter().copied().filter(|&i| matches!(changes[i], RowChange::Delete { .. })).collect();
    // A key matched by its shown text can fit two rows, so a total over
    // several could be right with an unpicked row among them: one statement a
    // row then, each checked for exactly one.
    let by_text = key_columns.iter().any(|&k| columns.get(k).is_some_and(|c| by_shown_text(engine, &c.type_name)));
    let batched = deletes.len() > 1 && !by_text;
    for i in order {
        if batched && matches!(changes[i], RowChange::Delete { .. }) {
            // All of them, where the first one falls.
            if deletes.first() == Some(&i) {
                for chunk in deletes.chunks(DELETE_BATCH) {
                    let keys: Vec<&[Option<String>]> =
                        chunk.iter().filter_map(|&c| if let RowChange::Delete { key } = &changes[c] { Some(key.as_slice()) } else { None }).collect();
                    let statement = delete_batch(engine, target, columns, key_columns, &keys)?;
                    steps.push(EditStep { change: chunk[0], rows: chunk.len(), verb: "DELETE", statement, row_key: Vec::new() });
                }
            }
            continue;
        }
        if let Some(mut statement) = edit_step(engine, target, columns, key_columns, &changes[i])? {
            let row_key = row_key(columns, key_columns, &changes[i]);
            // PostgreSQL says what key it gave the new row; MySQL and MariaDB
            // say it in the reply to the INSERT, Oracle not without out binds.
            if engine == Engine::Postgres && matches!(changes[i], RowChange::Insert { .. }) && row_key.iter().any(Option::is_none) {
                let d = engine.dialect();
                // As text: a statement with binds answers in binary.
                let names: Vec<String> = key_columns.iter().filter_map(|&k| columns.get(k).map(|c| format!("{}::text", d.quote_ident(&c.name)))).collect();
                statement.sql.push_str(" RETURNING ");
                statement.sql.push_str(&names.join(", "));
            }
            steps.push(EditStep { change: i, rows: 1, verb: changes[i].verb(), statement, row_key });
        }
    }
    let keys = key_columns.iter().map(|&k| column_bind(columns, k, None)).collect();
    Ok(EditPlan { engine, target: target.clone(), steps, key_columns: keys })
}

/// A value of column `i` as a bind.
fn column_bind(columns: &[EditColumn], i: usize, value: Option<String>) -> Bind {
    let c = columns.get(i);
    Bind::new(c.map(|c| c.name.clone()).unwrap_or_default(), c.map(|c| c.type_name.clone()).unwrap_or_default(), value)
        .with_bind_type(c.and_then(|c| c.bind_type.clone()))
}

/// The key a changed row has after its statement (see [`EditStep::row_key`]).
fn row_key(columns: &[EditColumn], key_columns: &[usize], change: &RowChange) -> Vec<Option<Bind>> {
    let typed = |values: &[(usize, Option<String>)], i: usize| values.iter().find(|(c, _)| *c == i).map(|(_, v)| v.clone());
    match change {
        RowChange::Delete { .. } => Vec::new(),
        RowChange::Update { key, values } => key_columns
            .iter()
            .zip(key)
            .map(|(&i, old)| Some(column_bind(columns, i, typed(values, i).unwrap_or_else(|| old.clone()))))
            .collect(),
        // A column left out, or typed as NULL, is the server's to fill.
        RowChange::Insert { values } => {
            key_columns.iter().map(|&i| typed(values, i).flatten().map(|v| column_bind(columns, i, Some(v)))).collect()
        }
    }
}

/// Value `v` of column `i` as the next bind; its placeholder.
fn placeholder(engine: Engine, columns: &[EditColumn], i: usize, v: Option<&str>, binds: &mut Vec<Bind>) -> Result<String, BindError> {
    let d = engine.dialect();
    let b = column_bind(columns, i, v.map(str::to_string));
    if stands_in(&b) {
        return Err(BindError::NotShown { column: b.column });
    }
    d.check_bind(&b)?;
    let p = d.placeholder(binds.len() + 1, &b);
    binds.push(b);
    Ok(p)
}

/// Whether a bind holds the grid's stand-in for a value instead of the value
/// ([`crate::is_stand_in`]), or bytes cut short as an agent is told them
/// (`0x4142…`).
fn stands_in(b: &Bind) -> bool {
    let Some(v) = b.value.as_deref() else { return false };
    crate::is_stand_in(v) || (b.kind == ValueKind::Binary && v.ends_with('…'))
}

/// Whether a key of this type is matched by the text the server shows it as,
/// which two rows may share: a MySQL `FLOAT`.
fn by_shown_text(engine: Engine, type_name: &str) -> bool {
    engine == Engine::MySql && type_name.eq_ignore_ascii_case("FLOAT")
}

/// The condition for a MySQL `FLOAT` key. The server shows one rounded to six
/// digits, so `k = 0.1` finds nothing: it is matched by the text the server
/// shows (`rhs` stands for `shown`), within a range the key's index can walk.
/// Two rows shown alike both match, and the statement's row count refuses that.
fn float_match(engine: Engine, type_name: &str, col: &str, shown: &str, rhs: &str) -> Option<String> {
    if !by_shown_text(engine, type_name) {
        return None;
    }
    let v: f64 = shown.trim().parse().ok()?;
    let by = v.abs() * 1e-5;
    Some(format!("{col} BETWEEN {:e} AND {:e} AND CAST({col} AS CHAR) = {rhs}", v - by, v + by))
}

/// One DELETE of the rows with `keys`: `IN (…)` on a single key column,
/// otherwise an OR of each row's key (also when a key holds NULL).
fn delete_batch(
    engine: Engine,
    target: &TableRef,
    columns: &[EditColumn],
    key_columns: &[usize],
    keys: &[&[Option<String>]],
) -> Result<BoundStatement, BindError> {
    let d = engine.dialect();
    let name = |i: usize| columns.get(i).map(|c| d.quote_ident(&c.name)).unwrap_or_default();
    let mut binds = Vec::new();
    let single = key_columns.len() == 1 && keys.iter().all(|k| k.first().is_some_and(Option::is_some));
    let w = if single {
        let i = key_columns[0];
        let mut list = Vec::with_capacity(keys.len());
        for key in keys {
            list.push(placeholder(engine, columns, i, key[0].as_deref(), &mut binds)?);
        }
        format!("{} IN ({})", name(i), list.join(", "))
    } else {
        let mut rows = Vec::with_capacity(keys.len());
        for key in keys {
            let mut parts = Vec::with_capacity(key.len());
            for (&i, v) in key_columns.iter().zip(key.iter()) {
                parts.push(match v {
                    Some(v) => format!("{} = {}", name(i), placeholder(engine, columns, i, Some(v), &mut binds)?),
                    None => format!("{} IS NULL", name(i)),
                });
            }
            rows.push(format!("({})", parts.join(" AND ")));
        }
        rows.join(" OR ")
    };
    Ok(BoundStatement { sql: format!("DELETE FROM {} WHERE {w}", target.qualified(engine)), binds })
}

/// One change as a bound statement; `None` for an update that sets nothing.
fn edit_step(
    engine: Engine,
    target: &TableRef,
    columns: &[EditColumn],
    key_columns: &[usize],
    change: &RowChange,
) -> Result<Option<BoundStatement>, BindError> {
    let d = engine.dialect();
    let table = target.qualified(engine);
    let name = |i: usize| columns.get(i).map(|c| d.quote_ident(&c.name)).unwrap_or_default();
    let mut binds: Vec<Bind> = Vec::new();
    let mut ph = |i: usize, v: Option<&str>, binds: &mut Vec<Bind>| placeholder(engine, columns, i, v, binds);
    let key_where = |key: &[Option<String>], binds: &mut Vec<Bind>, ph: &mut dyn FnMut(usize, Option<&str>, &mut Vec<Bind>) -> Result<String, BindError>| -> Result<String, BindError> {
        let mut parts = Vec::with_capacity(key.len());
        for (&i, v) in key_columns.iter().zip(key) {
            parts.push(match v {
                Some(v) => {
                    let p = ph(i, Some(v), binds)?;
                    let type_name = columns.get(i).map(|c| c.type_name.as_str()).unwrap_or_default();
                    float_match(engine, type_name, &name(i), v, &p).unwrap_or_else(|| format!("{} = {p}", name(i)))
                }
                // A NULL key is matched with IS NULL, with no bind.
                None => format!("{} IS NULL", name(i)),
            });
        }
        Ok(parts.join(" AND "))
    };
    let sql = match change {
        RowChange::Update { key, values } => {
            if values.is_empty() {
                return Ok(None);
            }
            let mut sets = Vec::with_capacity(values.len());
            for (i, v) in values {
                sets.push(format!("{} = {}", name(*i), ph(*i, v.as_deref(), &mut binds)?));
            }
            let w = key_where(key, &mut binds, &mut ph)?;
            format!("UPDATE {table} SET {} WHERE {w}", sets.join(", "))
        }
        RowChange::Delete { key } => {
            let w = key_where(key, &mut binds, &mut ph)?;
            format!("DELETE FROM {table} WHERE {w}")
        }
        RowChange::Insert { values } if values.is_empty() => d.insert_defaults(&table, &name(0)),
        RowChange::Insert { values } => {
            let names: Vec<String> = values.iter().map(|(i, _)| name(*i)).collect();
            let mut phs = Vec::with_capacity(values.len());
            for (i, v) in values {
                phs.push(ph(*i, v.as_deref(), &mut binds)?);
            }
            format!("INSERT INTO {table} ({})\nVALUES ({})", names.join(", "), phs.join(", "))
        }
    };
    Ok(Some(BoundStatement { sql, binds }))
}

impl EditPlan {
    pub fn is_empty(&self) -> bool {
        self.steps.is_empty()
    }

    /// One SELECT of the rows `saved` (the change's index and its whole key),
    /// each row led by that index as `jnana_row`, so each is matched to its
    /// change whatever the server made of the values. The keys are literals,
    /// not binds: PostgreSQL and MySQL answer a statement with binds in
    /// binary, and these rows must read as the table query's do, in text.
    pub fn read_back(&self, saved: &[(usize, Vec<Bind>)], style: LiteralStyle) -> String {
        let table = self.target.qualified(self.engine);
        let selects: Vec<String> = saved
            .iter()
            .map(|(change, key)| format!("SELECT {change} AS jnana_row, t.* FROM {table} t WHERE {}", self.key_match(key, style)))
            .collect();
        selects.join("\nUNION ALL\n")
    }

    /// [`Self::read_back`] as MySQL and MariaDB read the rows as they are now
    /// inside a transaction: a plain SELECT there sees the transaction's
    /// snapshot, a row another session has deleted included. One SELECT, as
    /// `FOR UPDATE` doesn't go on each part of a UNION; by the primary key's
    /// index, so it locks only the rows it reads.
    pub fn read_back_current(&self, saved: &[(usize, Vec<Bind>)], style: LiteralStyle) -> String {
        let table = self.target.qualified(self.engine);
        let matches: Vec<(usize, String)> = saved.iter().map(|(change, key)| (*change, self.key_match(key, style))).collect();
        let whens: Vec<String> = matches.iter().map(|(change, m)| format!("WHEN {m} THEN {change}")).collect();
        let any: Vec<String> = matches.iter().map(|(_, m)| format!("({m})")).collect();
        format!("SELECT CASE {} END AS jnana_row, t.* FROM {table} t FORCE INDEX (PRIMARY) WHERE {} FOR UPDATE", whens.join(" "), any.join(" OR "))
    }

    /// The condition that finds the row with `key`.
    fn key_match(&self, key: &[Bind], style: LiteralStyle) -> String {
        let d = self.engine.dialect();
        let parts: Vec<String> = key
            .iter()
            .map(|b| {
                let col = d.quote_ident(&b.column);
                match b.value.as_deref() {
                    Some(v) => float_match(self.engine, &b.type_name, &col, v, &d.quote_literal(v, style)).unwrap_or_else(|| {
                        // PostgreSQL: cast as the statement's own bind is. A
                        // bare literal is not of the column's type: `0.1`
                        // never equals a `real`, an unknown string is read
                        // as an oid for a `reg*` and refused for a composite.
                        match b.bind_type.as_deref().filter(|t| self.engine == Engine::Postgres && !t.is_empty()) {
                            Some(t) => format!("{col} = CAST({} AS {t})", d.quote_literal(v, style)),
                            None => format!("{col} = {}", d.literal(&b.type_name, Some(v), style)),
                        }
                    }),
                    None => format!("{col} IS NULL"),
                }
            })
            .collect();
        parts.join(" AND ")
    }

    /// The statements' SQL with placeholders, in order (what the gate sees).
    pub fn texts(&self) -> Vec<String> {
        self.steps.iter().map(|s| s.statement.sql.clone()).collect()
    }

    /// The statements with every value written as a literal, as one
    /// transaction (`BEGIN;` … `COMMIT;`): for copying only, never run.
    pub fn literal_script(&self, style: LiteralStyle) -> String {
        let mut out = String::new();
        if self.engine.capabilities().begins_explicitly {
            out.push_str("BEGIN;\n");
        }
        for s in &self.steps {
            out.push_str(&s.statement.literal(self.engine, style));
            out.push_str(";\n");
        }
        out.push_str("COMMIT;");
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn columns() -> Vec<EditColumn> {
        vec![
            EditColumn::new("id", "int8", None),
            EditColumn::new("customer_id", "int8", None),
            EditColumn::new("status", "text", None),
            EditColumn::new("total", "numeric(12,2)", None),
            EditColumn::new("placed_at", "timestamptz", None),
        ]
    }

    fn typed() -> Vec<EditColumn> {
        vec![
            EditColumn::new("id", "INT8", Some("bigint".into())),
            EditColumn::new("customer_id", "INT8", Some("bigint".into())),
            EditColumn::new("status", "VARCHAR", Some("character varying".into())),
            EditColumn::new("total", "NUMERIC", Some("numeric".into())),
            EditColumn::new("placed_at", "TIMESTAMPTZ", Some("timestamp with time zone".into())),
        ]
    }

    fn plan(engine: Engine, t: &TableRef, cols: &[EditColumn], keys: &[usize], changes: &[RowChange]) -> EditPlan {
        edit_plan(engine, t, cols, keys, changes).unwrap()
    }

    fn one(engine: Engine, t: &TableRef, cols: &[EditColumn], keys: &[usize], change: RowChange) -> Option<BoundStatement> {
        plan(engine, t, cols, keys, &[change]).steps.pop().map(|s| s.statement)
    }

    #[test]
    fn a_plans_literal_form_runs_updates_first() {
        let changes = vec![
            RowChange::Insert { values: vec![(1, Some("31677".into())), (2, Some("pending".into())), (3, Some("58.22".into()))] },
            RowChange::Delete { key: vec![Some("25".into())] },
            RowChange::Update { key: vec![Some("10".into())], values: vec![(2, Some("cancelled".into()))] },
        ];
        let p = plan(Engine::Postgres, &TableRef::new("public", "orders"), &columns(), &[0], &changes);
        assert_eq!(
            p.literal_script(LiteralStyle::default()),
            "BEGIN;\n\
             UPDATE public.orders SET status = 'cancelled' WHERE id = 10;\n\
             DELETE FROM public.orders WHERE id = 25;\n\
             INSERT INTO public.orders (customer_id, status, total)\nVALUES (31677, 'pending', 58.22) RETURNING id::text;\n\
             COMMIT;"
        );
        assert_eq!(edit_order(&changes), [2, 1, 0]);
        assert_eq!(p.steps.iter().map(|s| s.change).collect::<Vec<_>>(), [2, 1, 0]);
        assert_eq!(p.steps.iter().map(|s| s.verb).collect::<Vec<_>>(), ["UPDATE", "DELETE", "INSERT"]);
    }

    /// The read after a save: one SELECT, each row tagged with its change;
    /// an updated key is read by its new value, a server-made key has none.
    #[test]
    fn saved_rows_are_read_back_by_key_in_one_statement() {
        let changes = vec![
            RowChange::Update { key: vec![Some("10".into())], values: vec![(0, Some("11".into()))] },
            RowChange::Insert { values: vec![(2, Some("new".into()))] },
        ];
        for (engine, returns) in [(Engine::Postgres, true), (Engine::MySql, false)] {
            let p = plan(engine, &TableRef::new("shop", "orders"), &columns(), &[0], &changes);
            assert_eq!(p.steps[1].statement.sql.contains(" RETURNING "), returns, "{}", p.steps[1].statement.sql);
            assert_eq!(p.steps[0].row_key.iter().map(|b| b.as_ref().and_then(|b| b.value.clone())).collect::<Vec<_>>(), [Some("11".to_string())]);
            assert_eq!(p.steps[1].row_key, [None]);
        }
        let p = plan(Engine::MySql, &TableRef::new("shop", "orders"), &columns(), &[0], &changes);
        let key = |v: &str| vec![Bind::new("id", "int8", Some(v.into()))];
        assert_eq!(
            p.read_back(&[(0, key("11")), (1, key("12"))], LiteralStyle::default()),
            "SELECT 0 AS jnana_row, t.* FROM `shop`.`orders` t WHERE `id` = 11\nUNION ALL\nSELECT 1 AS jnana_row, t.* FROM `shop`.`orders` t WHERE `id` = 12"
        );
        // A key that is text is quoted, whatever it holds.
        let odd = vec![Bind::new("code", "text", Some("a' OR '1'='1".into()))];
        assert!(p.read_back(&[(0, odd)], LiteralStyle::default()).ends_with("`code` = 'a'' OR ''1''=''1'"));
    }

    /// A PostgreSQL key is read back as the statement finds it: cast to the
    /// column's type.
    #[test]
    fn a_postgresql_key_is_read_back_cast_to_its_type() {
        let columns = vec![EditColumn::new("k", "FLOAT4", Some("real".into())), EditColumn::new("v", "TEXT", Some("text".into()))];
        let changes = vec![RowChange::Update { key: vec![Some("0.1".into())], values: vec![(1, Some("x".into()))] }];
        let p = plan(Engine::Postgres, &TableRef::new("s", "t"), &columns, &[0], &changes);
        let key = p.steps[0].row_key[0].clone().expect("a key");
        let sql = p.read_back(&[(0, vec![key])], LiteralStyle::default());
        assert!(sql.ends_with("WHERE k = CAST('0.1' AS real)"), "{sql}");
    }

    #[test]
    fn nulls_composite_keys_and_dialects() {
        let cols = columns();
        let t = TableRef::new("shop", "orders");
        let lit = |e: Engine, s: Option<BoundStatement>| s.unwrap().literal(e, LiteralStyle::default());
        let change = RowChange::Update { key: vec![Some("1".into()), None], values: vec![(2, None), (3, Some("1.5".into()))] };
        assert_eq!(
            lit(Engine::MySql, one(Engine::MySql, &t, &cols, &[0, 4], change)),
            "UPDATE `shop`.`orders` SET `status` = NULL, `total` = 1.5 WHERE `id` = 1 AND `placed_at` IS NULL"
        );
        assert_eq!(
            lit(Engine::MySql, one(Engine::MySql, &t, &cols, &[0], RowChange::Insert { values: vec![] })),
            "INSERT INTO `shop`.`orders` () VALUES ()"
        );
        let ora = vec![EditColumn::new("ID", "NUMBER", None), EditColumn::new("PLACED", "DATE", None)];
        let change = RowChange::Update { key: vec![Some("7".into())], values: vec![(1, Some("2026-11-30 19:21:56".into()))] };
        assert_eq!(
            lit(Engine::Oracle, one(Engine::Oracle, &TableRef::new("JNANA", "ORDERS"), &ora, &[0], change)),
            "UPDATE JNANA.ORDERS SET PLACED = TO_DATE('2026-11-30 19:21:56', 'YYYY-MM-DD HH24:MI:SS') WHERE ID = 7"
        );
        let p = plan(Engine::Oracle, &TableRef::new("T", "T"), &ora, &[0], &[RowChange::Delete { key: vec![Some("1".into())] }]);
        assert_eq!(p.literal_script(LiteralStyle::default()), "DELETE FROM T.T WHERE ID = 1;\nCOMMIT;");
        let empty = RowChange::Update { key: vec![Some("1".into())], values: vec![] };
        assert!(one(Engine::Postgres, &t, &cols, &[0], empty).is_none());
    }

    /// Many rows go by key in one statement, 1,000 at a time; a composite
    /// key, or a NULL in one, as an OR of rows.
    #[test]
    fn deletes_are_batched_by_key() {
        let t = TableRef::new("public", "orders");
        let delete = |keys: &[&str]| RowChange::Delete { key: keys.iter().map(|k| (*k != "-").then(|| k.to_string())).collect() };
        let p = plan(Engine::Postgres, &t, &columns(), &[0], &[delete(&["1"]), delete(&["2"])]);
        assert_eq!(p.steps.len(), 1);
        assert_eq!((p.steps[0].rows, p.steps[0].statement.sql.as_str()), (2, "DELETE FROM public.orders WHERE id IN ($1, $2)"));
        let many: Vec<RowChange> = (0..2500).map(|i| delete(&[&i.to_string()])).collect();
        let p = plan(Engine::Oracle, &t, &columns(), &[0], &many);
        assert_eq!(p.steps.iter().map(|s| (s.change, s.rows)).collect::<Vec<_>>(), [(0, 1000), (1000, 1000), (2000, 500)]);
        let p = plan(Engine::MySql, &t, &columns(), &[0, 4], &[delete(&["1", "a"]), delete(&["2", "-"])]);
        assert_eq!(
            p.steps[0].statement.sql,
            "DELETE FROM `public`.`orders` WHERE (`id` = ? AND `placed_at` = ?) OR (`id` = ? AND `placed_at` IS NULL)"
        );
    }

    /// Inside a transaction MySQL reads the rows as they are now: one SELECT
    /// by the primary key, `FOR UPDATE`, classed as a read.
    #[test]
    fn mysql_reads_past_its_snapshot_as_one_locking_select() {
        let t = TableRef::new("shop", "orders");
        let p = plan(Engine::MySql, &t, &columns(), &[0], &[RowChange::Delete { key: vec![Some("1".into())] }]);
        let key = |id: &str| vec![Bind::new("id", "int4", Some(id.to_string()))];
        let sql = p.read_back_current(&[(0, key("11")), (1, key("12"))], LiteralStyle::default());
        assert!(sql.starts_with("SELECT CASE WHEN `id` = "), "{sql}");
        assert!(sql.contains(" THEN 0 WHEN ") && sql.ends_with(" FOR UPDATE") && sql.contains("FORCE INDEX (PRIMARY)") && !sql.contains("UNION"), "{sql}");
        assert_eq!(crate::safety::classify(&sql, Engine::MySql), crate::StatementClass::Read);
    }

    /// A stand-in for a value is never written back or used to find a row.
    #[test]
    fn a_value_that_is_not_shown_cannot_be_edited_or_keyed_on() {
        let t = TableRef::new("s", "t");
        let cols = |ty: &str| vec![EditColumn::new("id", "NUMBER", None), EditColumn::new("v", ty, None)];
        let refused = |engine, ty: &str, key: &str, value: &str| {
            let change = RowChange::Update { key: vec![Some(key.into())], values: vec![(1, Some(value.into()))] };
            matches!(edit_plan(engine, &t, &cols(ty), &[0], &[change]), Err(BindError::NotShown { .. }))
        };
        assert!(refused(Engine::Oracle, "OBJECT", "1", &crate::undecodable("POINT_T")));
        assert!(refused(Engine::Oracle, "CLOB", "1", &crate::not_shown("CLOB of 9 characters")));
        assert!(refused(Engine::Oracle, "VARCHAR2", &crate::undecodable("JSON"), "x"), "as a key");
        assert!(refused(Engine::MySql, "BLOB", "1", "0x4142…"));
        assert!(!refused(Engine::Oracle, "VARCHAR2", "1", "<undecodable JSON>"), "text may say anything: it has no mark");
        assert!(!refused(Engine::MySql, "BLOB", "1", "0x4142"));
    }

    #[test]
    fn a_mysql_float_key_is_matched_by_the_text_shown() {
        let columns = vec![EditColumn::new("r", "FLOAT", None), EditColumn::new("n", "INT", None)];
        let change = RowChange::Update { key: vec![Some("0.5".into())], values: vec![(1, Some("2".into()))] };
        let step = one(Engine::MySql, &TableRef::new("shop", "t"), &columns, &[0], change).expect("a statement");
        assert!(step.sql.contains("WHERE `r` BETWEEN 4.9999") && step.sql.ends_with("AND CAST(`r` AS CHAR) = ?"), "{}", step.sql);
        assert_eq!(step.binds.len(), 2);
    }

    /// Two rows may show the same FLOAT, so a total over several deletes could
    /// be right with an unpicked row in it: each goes alone.
    #[test]
    fn deletes_by_a_mysql_float_key_go_one_row_each() {
        let columns = vec![EditColumn::new("r", "FLOAT", None)];
        let changes = [RowChange::Delete { key: vec![Some("0.1".into())] }, RowChange::Delete { key: vec![Some("0.2".into())] }];
        let t = TableRef::new("shop", "t");
        let p = plan(Engine::MySql, &t, &columns, &[0], &changes);
        assert_eq!(p.steps.iter().map(|s| s.rows).collect::<Vec<_>>(), [1, 1]);
        let ints = vec![EditColumn::new("r", "INT", None)];
        assert_eq!(plan(Engine::MySql, &t, &ints, &[0], &changes).steps.iter().map(|s| s.rows).collect::<Vec<_>>(), [2]);
    }

    /// Types that only look numeric by their names, and MariaDB's bits and
    /// bytes as literals.
    #[test]
    fn literals_follow_what_a_type_holds() {
        use crate::ValueKind;
        for name in ["INT4[]", "INT4RANGE", "INT8MULTIRANGE", "POINT", "BIT"] {
            assert_eq!(ValueKind::from_type_name(name), ValueKind::Other, "{name}");
        }
        assert_eq!(ValueKind::from_type_name("INTERVAL"), ValueKind::Temporal);
        let my = |ty: &str, v: &str| crate::sql::literal(Engine::MySql, ty, Some(v));
        assert_eq!(my("BIT", "170"), "170");
        assert_eq!(my("VARBINARY", "0x4142"), "X'4142'");
        assert_eq!(my("GEOMETRY", "0x00"), "X'00'");
        assert_eq!(my("VARCHAR", "0x41"), "'0x41'");
    }

    #[test]
    fn placeholders_per_engine() {
        let t = TableRef::new("public", "orders");
        let change = || RowChange::Update { key: vec![Some("10".into())], values: vec![(2, Some("cancelled".into()))] };
        let pg = one(Engine::Postgres, &t, &typed(), &[0], change()).unwrap();
        assert_eq!(pg.sql, "UPDATE public.orders SET status = CAST($1 AS character varying) WHERE id = CAST($2 AS bigint)");
        assert!(!pg.sql.contains("varying("), "no modifier in the cast");
        let bare = one(Engine::Postgres, &t, &columns(), &[0], change()).unwrap();
        assert_eq!(bare.sql, "UPDATE public.orders SET status = $1 WHERE id = $2");
        let my = one(Engine::MySql, &t, &columns(), &[0], change()).unwrap();
        assert_eq!(my.sql, "UPDATE `public`.`orders` SET `status` = ? WHERE `id` = ?");
        // Oracle's catalog reports unquoted names in upper case: those stay
        // bare, and a lower-case name is quoted (it names another column).
        let upper: Vec<EditColumn> =
            columns().into_iter().map(|c| EditColumn::new(&c.name.to_uppercase(), &c.type_name, None)).collect();
        let ora = one(Engine::Oracle, &TableRef::new("JNANA", "ORDERS"), &upper, &[0], change()).unwrap();
        assert_eq!(ora.sql, "UPDATE JNANA.ORDERS SET STATUS = :1 WHERE ID = :2");
        let lower = one(Engine::Oracle, &TableRef::new("JNANA", "ORDERS"), &columns(), &[0], change()).unwrap();
        assert_eq!(lower.sql, "UPDATE JNANA.ORDERS SET \"status\" = :1 WHERE \"id\" = :2");
        assert_eq!(pg.binds.iter().map(|b| b.value.as_deref()).collect::<Vec<_>>(), [Some("cancelled"), Some("10")]);
        assert_eq!(pg.binds[0].column, "status");
    }

    #[test]
    fn a_null_key_has_no_bind() {
        let s = one(Engine::Postgres, &TableRef::new("public", "orders"), &columns(), &[0, 4], RowChange::Delete {
            key: vec![Some("3".into()), None],
        })
        .unwrap();
        assert_eq!(s.sql, "DELETE FROM public.orders WHERE id = $1 AND placed_at IS NULL");
        assert_eq!(s.binds.len(), 1);
    }

    #[test]
    fn mysql_booleans_and_oracle_wrappers() {
        let my = vec![EditColumn::new("id", "INT", None), EditColumn::new("active", "BOOLEAN", None)];
        let s = one(Engine::MySql, &TableRef::new("shop", "t"), &my, &[0], RowChange::Update {
            key: vec![Some("1".into())],
            values: vec![(1, Some("true".into()))],
        })
        .unwrap();
        assert_eq!(s.literal(Engine::MySql, LiteralStyle::default()), "UPDATE `shop`.`t` SET `active` = 1 WHERE `id` = 1");
        let ora = vec![
            EditColumn::new("ID", "NUMBER", None),
            EditColumn::new("D", "DATE", None),
            EditColumn::new("TS", "TIMESTAMP(6)", None),
            EditColumn::new("R", "RAW", None),
        ];
        let s = one(Engine::Oracle, &TableRef::new("J", "T"), &ora, &[0], RowChange::Update {
            key: vec![Some("1".into())],
            values: vec![
                (1, Some("2026-11-30".into())),
                (2, Some("2026-11-30 19:21:56".into())),
                (3, Some("CAFE".into())),
            ],
        })
        .unwrap();
        assert_eq!(
            s.sql,
            "UPDATE J.T SET D = TO_DATE(:1, 'YYYY-MM-DD'), TS = TO_TIMESTAMP(:2, 'YYYY-MM-DD HH24:MI:SS'), R = HEXTORAW(:3) WHERE ID = :4"
        );
        assert_eq!(
            s.literal(Engine::Oracle, LiteralStyle::default()),
            "UPDATE J.T SET D = DATE '2026-11-30', TS = TIMESTAMP '2026-11-30 19:21:56', R = HEXTORAW('CAFE') WHERE ID = 1"
        );
        let err = edit_plan(Engine::Oracle, &TableRef::new("J", "T"), &ora, &[0], &[RowChange::Update {
            key: vec![Some("1".into())],
            values: vec![(0, Some("1,5".into()))],
        }])
        .unwrap_err();
        assert_eq!(err, BindError::NotANumber { column: "ID".into(), value: "1,5".into() });
        assert_eq!(err.message(), "ID needs a number.");
    }

    #[test]
    fn values_never_enter_the_sql() {
        for evil in ["x'); DROP TABLE t; --", "\\'", "$1", "?", ":1"] {
            for engine in Engine::ALL {
                let s = one(engine, &TableRef::new("s", "t"), &columns(), &[0], RowChange::Update {
                    key: vec![Some("1".into())],
                    values: vec![(2, Some(evil.into()))],
                })
                .unwrap();
                assert!(!s.sql.contains("DROP"), "{engine:?}: {}", s.sql);
                assert_eq!(s.binds.len(), 2);
                assert_eq!(s.binds[0].value.as_deref(), Some(evil));
            }
        }
    }

    #[test]
    fn literal_style_under_no_backslash_escapes() {
        let s = one(Engine::MySql, &TableRef::new("s", "t"), &columns(), &[0], RowChange::Update {
            key: vec![Some("1".into())],
            values: vec![(2, Some("a\\b".into()))],
        })
        .unwrap();
        assert!(s.literal(Engine::MySql, LiteralStyle::default()).contains("'a\\\\b'"));
        let plain = LiteralStyle::from_sql_mode("STRICT_TRANS_TABLES,NO_BACKSLASH_ESCAPES");
        assert!(s.literal(Engine::MySql, plain).contains("'a\\b'"));
    }

    #[test]
    fn values_lines_and_logged_forms() {
        let t = TableRef::new("public", "orders");
        let change = RowChange::Update { key: vec![Some("10".into())], values: vec![(2, Some("cancelled".into()))] };
        let pg = one(Engine::Postgres, &t, &columns(), &[0], change.clone()).unwrap();
        let style = LiteralStyle::default();
        assert_eq!(pg.values_line(Engine::Postgres, style), "$1 = 'cancelled', $2 = 10");
        assert_eq!(
            pg.logged(Engine::Postgres, style),
            "UPDATE public.orders SET status = $1 WHERE id = $2  -- $1 = 'cancelled', $2 = 10"
        );
        let my = one(Engine::MySql, &t, &columns(), &[0], change.clone()).unwrap();
        assert_eq!(my.values_line(Engine::MySql, style), "1 = 'cancelled', 2 = 10");
        let ora = one(Engine::Oracle, &t, &columns(), &[0], change).unwrap();
        assert_eq!(ora.values_line(Engine::Oracle, style), ":1 = 'cancelled', :2 = 10");
        let null = one(Engine::Postgres, &t, &columns(), &[0], RowChange::Update {
            key: vec![Some("10".into())],
            values: vec![(2, None)],
        })
        .unwrap();
        assert_eq!(null.values_line(Engine::Postgres, style), "$1 = NULL, $2 = 10");
        let long = "x".repeat(200);
        let s = one(Engine::Postgres, &t, &columns(), &[0], RowChange::Update {
            key: vec![Some("10".into())],
            values: vec![(2, Some(long.clone()))],
        })
        .unwrap();
        let line = s.values_line(Engine::Postgres, style);
        assert!(line.contains('…') && line.chars().count() < 140, "{line}");
        assert!(s.copied(Engine::Postgres, style).contains(&long), "the copy is always full");
    }
}
