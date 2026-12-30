//! Oracle dictionary readers over the metadata session, and `EXPLAIN PLAN`.

use std::collections::HashMap;
use std::time::Instant;

use anyhow::{Context as _, Result, anyhow};
use oracle_rs::{Connection, LobValue, Value};

use crate::{
    ColumnInfo, DbObject, Engine, ObjectKind, Origin, Tracer,
    inspect::{self, ConstraintInfo, ConstraintKind, IndexInfo},
    engine::oracle::driver::{FETCH_BATCH, column_type, describe_error, index_expression, is_not_null_check, traced_sql},
    plan::Plan,
    sql::quote_ident,
};

/// The metadata session of an Oracle connection (one, opened lazily by the
/// scheduler): every dictionary query and `EXPLAIN PLAN`.
pub(crate) struct OraMeta {
    meta: Connection,
    /// `USER` of the sessions (the proxy target under proxy login): index
    /// sizes come from `USER_SEGMENTS`, so only for indexes it owns.
    user: String,
    /// Whether `ALL_TAB_COLUMNS.DATA_DEFAULT_VC` exists (23ai and later, from
    /// the server version; the dictionary probe took up to 2.6 s on podimpl).
    /// Older servers only have the LONG column `DATA_DEFAULT`, and naming the
    /// new one there is ORA-00904.
    has_default_vc: bool,
    /// Whether `ALL_TAB_COLUMNS.IDENTITY_COLUMN` exists (12c and later).
    has_identity: bool,
    /// `DBMS_METADATA` transform parameters set on `meta` (once per session).
    ddl_transforms: tokio::sync::OnceCell<()>,
}

impl OraMeta {
    /// `user`: the sessions' `USER`; `version`: the server's version
    /// (`Oracle 23.4.0.24.5`), whose major number picks the dictionary columns.
    pub(crate) fn new(meta: Connection, user: String, version: &str) -> Self {
        let major = oracle_major(version);
        Self { meta, user, has_default_vc: major >= 23, has_identity: major >= 12, ddl_transforms: tokio::sync::OnceCell::new() }
    }

    pub(crate) async fn ping(&self) -> bool {
        !self.meta.is_closed() && self.meta.ping().await.is_ok()
    }

    pub(crate) async fn close(&self) {
        let _ = self.meta.close().await;
    }

    pub(crate) async fn meta_query(&self, sql: &str, tracer: &Tracer) -> Result<Vec<Vec<Option<String>>>> {
        self.meta_query_with(sql, &[], tracer).await
    }

    /// [`Self::meta_query`] with bind values, one per placeholder occurrence
    /// (`:1`, `:2`, … in order). The dictionary queries bind the owner and
    /// table instead of quoting them in: one shared cursor for every table,
    /// so a table opened for the first time skips the hard parse (~1.1-1.5 s
    /// a query on podimpl, against ~0.1-0.3 s for a parsed one).
    pub(super) async fn meta_query_with(&self, sql: &str, binds: &[&str], tracer: &Tracer) -> Result<Vec<Vec<Option<String>>>> {
        let started = Instant::now();
        let traced = traced_sql(sql, binds);
        let params: Vec<Value> = binds.iter().map(|b| Value::String((*b).to_string())).collect();
        let mut out = Vec::new();
        let mut result = match self.meta.query(sql, &params).await {
            Ok(r) => r,
            Err(e) => {
                let msg = describe_error(&e);
                tracer.record(Origin::Internal, &traced, started, Err(msg.clone()));
                return Err(anyhow!(msg)).context("loading schema");
            }
        };
        let cursor_id = result.cursor_id;
        loop {
            for row in &result.rows {
                out.push(
                    (0..result.columns.len())
                        .map(|i| row.get(i).filter(|v| !v.is_null()).map(|v| v.to_string()))
                        .collect(),
                );
            }
            if !result.has_more_rows || cursor_id == 0 {
                break;
            }
            if out.len() > 100_000 {
                // Stopping early: the cursor still has rows, so give it up.
                // A partial dictionary read is never returned as complete
                // (the explorer would store it as the whole schema).
                self.meta.release_cursor(cursor_id).await;
                let msg = format!("More than {} rows: the read was stopped and nothing is shown from it.", out.len());
                tracer.record(Origin::Internal, &traced, started, Err(msg.clone()));
                return Err(anyhow!(msg));
            }
            let cols = result.columns.clone();
            result = match self.meta.fetch_more(cursor_id, &cols, FETCH_BATCH).await {
                Ok(next) => next,
                Err(e) => {
                    // Not every driver error queues the cursor's close.
                    self.meta.release_cursor(cursor_id).await;
                    let msg = describe_error(&e);
                    tracer.record(Origin::Internal, &traced, started, Err(msg.clone()));
                    return Err(anyhow!(msg));
                }
            };
            result.columns = cols;
        }
        tracer.record(Origin::Internal, &traced, started, Ok(format!("{} rows", out.len())));
        Ok(out)
    }

    async fn meta_exec(&self, sql: &str, tracer: &Tracer) -> Result<()> {
        let started = Instant::now();
        let r = self.meta.execute(sql, &[]).await;
        tracer.record(Origin::Internal, sql, started, r.as_ref().map(|_| "done".into()).map_err(describe_error));
        r.map(|_| ()).map_err(|e| anyhow!(describe_error(&e)))
    }

    /// `EXPLAIN PLAN` on the metadata session (it inserts into PLAN_TABLE,
    /// which must not open a transaction on the user's session), then reads
    /// the rows for the tree and `DBMS_XPLAN.DISPLAY` for the raw text.
    pub(crate) async fn explain(&self, stmt: &str, schema: Option<&str>, tracer: &Tracer) -> Result<Plan> {
        // Resolve names in the tab's schema; back to the user's own after.
        let other = schema.filter(|s| *s != self.user);
        if let Some(s) = other {
            self.meta_exec(&format!("ALTER SESSION SET CURRENT_SCHEMA = {}", quote_ident(s, Engine::Oracle)), tracer).await?;
        }
        let result = self.explain_here(stmt, tracer).await;
        if other.is_some() {
            let _ = self.meta_exec(&format!("ALTER SESSION SET CURRENT_SCHEMA = {}", quote_ident(&self.user, Engine::Oracle)), tracer).await;
        }
        result
    }

    async fn explain_here(&self, stmt: &str, tracer: &Tracer) -> Result<Plan> {
        let id = format!("jnana_{}", &uuid::Uuid::new_v4().simple().to_string()[..12]);
        self.meta_exec(&format!("EXPLAIN PLAN SET STATEMENT_ID = '{id}' FOR {stmt}"), tracer).await?;
        let result = async {
            let rows = self
                .meta_query(
                    &format!(
                        "SELECT id, parent_id, operation, options, object_owner, object_name, cardinality, cost,
       access_predicates, filter_predicates
FROM plan_table WHERE statement_id = '{id}' ORDER BY id"
                    ),
                    tracer,
                )
                .await?;
            let raw = self
                .meta_query(&format!("SELECT plan_table_output FROM TABLE(DBMS_XPLAN.DISPLAY('PLAN_TABLE', '{id}', 'TYPICAL'))"), tracer)
                .await?
                .into_iter()
                .map(|r| r.into_iter().next().flatten().unwrap_or_default())
                .collect::<Vec<_>>()
                .join("\n");
            crate::plan::parse_oracle(&rows, raw)
        }
        .await;
        // Always clean up, also when reading failed.
        // EXPLAIN PLAN's insert is not committed: rolling it back removes the
        // rows even where a private PLAN_TABLE refuses the DELETE.
        let _ = self.meta_exec("ROLLBACK", tracer).await;
        result
    }

    pub(crate) async fn list_objects(&self, tracer: &Tracer) -> Result<Vec<DbObject>> {
        // Only schemas not maintained by Oracle itself (12c+), so SYS & co stay out of the way.
        let sql = "SELECT t.owner, t.table_name, 'TABLE', t.num_rows, NULL
FROM all_tables t JOIN all_users u ON u.username = t.owner
WHERE u.oracle_maintained = 'N' AND t.nested = 'NO' AND t.secondary = 'N'
UNION ALL
SELECT v.owner, v.view_name, 'VIEW', NULL, NULL
FROM all_views v JOIN all_users u ON u.username = v.owner
WHERE u.oracle_maintained = 'N'
UNION ALL
SELECT m.owner, m.mview_name, 'MVIEW', NULL, NULL
FROM all_mviews m JOIN all_users u ON u.username = m.owner
WHERE u.oracle_maintained = 'N'
ORDER BY 1, 2";
        let rows = self.meta_query(sql, tracer).await?;
        Ok(rows
            .into_iter()
            .map(|r| DbObject {
                schema: r[0].clone().unwrap_or_default(),
                name: r[1].clone().unwrap_or_default(),
                kind: match r[2].as_deref() {
                    Some("VIEW") => ObjectKind::View,
                    Some("MVIEW") => ObjectKind::MaterializedView,
                    _ => ObjectKind::Table,
                },
                row_estimate: r[3].as_deref().and_then(|s| s.parse().ok()),
                size_bytes: None,
            })
            .collect())
    }

    /// The columns of one table or view (the scheduler shares reads of the
    /// same table between callers).
    pub(crate) async fn list_columns(&self, schema: &str, table: &str, tracer: &Tracer) -> Result<Vec<ColumnInfo>> {
        self.read_columns(schema, table, false, tracer).await
    }

    /// The comment of a table or view; a materialized view's is kept apart
    /// (in `ALL_TAB_COMMENTS` its container table carries the server's own
    /// "snapshot table for …").
    pub(crate) async fn table_comment(&self, schema: &str, name: &str, kind: ObjectKind, tracer: &Tracer) -> Result<Option<String>> {
        let sql = match kind {
            ObjectKind::MaterializedView => "SELECT comments FROM all_mview_comments WHERE owner = :1 AND mview_name = :2",
            _ => "SELECT comments FROM all_tab_comments WHERE owner = :1 AND table_name = :2",
        };
        let rows = self.meta_query_with(sql, &[schema, name], tracer).await?;
        Ok(inspect::comment(rows.into_iter().next().and_then(|r| r.into_iter().next().flatten())))
    }

    /// Every column of `schema`, or of every schema Oracle does not
    /// maintain, in one query (defaults left out before 23ai: see
    /// [`crate::catalog::ora_all_columns_sql`]).
    pub(crate) async fn all_columns(&self, schema: Option<&str>, tracer: &Tracer) -> Result<Vec<crate::catalog::CatalogColumn>> {
        let own = schema == Some(self.user.as_str());
        let (sql, binds) = crate::catalog::ora_all_columns_sql(schema, self.has_default_vc, self.has_identity, own);
        let binds: Vec<&str> = binds.iter().map(String::as_str).collect();
        let rows = self.meta_query_with(&sql, &binds, tracer).await?;
        Ok(rows.iter().map(crate::catalog::ora_column).collect())
    }

    /// Every foreign key of `schema`, or of every schema Oracle does not
    /// maintain, in one query.
    pub(crate) async fn foreign_keys(&self, schema: Option<&str>, tracer: &Tracer) -> Result<Vec<crate::catalog::ForeignKey>> {
        let (sql, binds) = crate::catalog::ora_foreign_keys_sql(schema);
        let binds: Vec<&str> = binds.iter().map(String::as_str).collect();
        let rows = self.meta_query_with(&sql, &binds, tracer).await?;
        Ok(crate::catalog::group_foreign_keys(&rows, crate::catalog::text_rule))
    }

    /// The dictionary is read with flat queries, not correlated subqueries:
    /// on a 19c with a large dictionary (podimpl, ~150k columns) a primary-key
    /// subquery per column cost ~200 ms a column (26 s for 107 columns). The
    /// primary and foreign key columns come from a materialized WITH (one
    /// read: ~1.2 s cold, ~0.25 s warm on podimpl), so the Columns tab marks
    /// them without reading the constraints.
    ///
    /// `detailed` is the Table details' read: it brings each column's comment
    /// and how an identity is generated.
    async fn read_columns(&self, schema: &str, table: &str, detailed: bool, tracer: &Tracer) -> Result<Vec<ColumnInfo>> {
        let (comment_column, comment_join) = if detailed {
            (
                "m.comments",
                "\nLEFT JOIN all_col_comments m ON m.owner = c.owner AND m.table_name = c.table_name AND m.column_name = c.column_name",
            )
        } else {
            ("NULL", "")
        };
        // 12c's, as the identity column is.
        let on_null_column = if self.has_identity { "c.default_on_null" } else { "NULL" };
        let has_vc = self.has_default_vc;
        let default_column = if has_vc { "c.data_default_vc" } else { "NULL" };
        // An identity column's default is its internal sequence
        // ("ISEQ$$_171885".nextval): it is shown as an identity instead.
        let identity_column = if self.has_identity { "c.identity_column" } else { "NULL" };
        let not_identity = if self.has_identity { " AND c.identity_column = 'NO'" } else { "" };
        let sql = format!(
            "WITH keys AS (SELECT /*+ MATERIALIZE */ kc.column_name, k.constraint_type
  FROM all_constraints k JOIN all_cons_columns kc
    ON kc.owner = k.owner AND kc.constraint_name = k.constraint_name AND kc.table_name = k.table_name
  WHERE k.owner = :1 AND k.table_name = :2 AND k.constraint_type IN ('P', 'R'))
SELECT c.column_name,
       c.data_type, c.char_length, c.char_used, c.data_length, c.data_precision, c.data_scale,
       c.nullable,
       (SELECT 'Y' FROM keys WHERE keys.column_name = c.column_name AND keys.constraint_type = 'P' AND ROWNUM = 1),
       {default_column},
       c.default_length,
       (SELECT 'Y' FROM keys WHERE keys.column_name = c.column_name AND keys.constraint_type = 'R' AND ROWNUM = 1),
       {identity_column},
       c.virtual_column,
       {on_null_column},
       {comment_column}
FROM all_tab_cols c{comment_join}
WHERE c.owner = :3 AND c.table_name = :4 AND c.user_generated = 'YES'
ORDER BY c.column_id"
        );
        let rows = self.meta_query_with(&sql, &[schema, table, schema, table], tracer).await?;
        // Before 23ai the default is only in the LONG DATA_DEFAULT, which comes
        // a row per round trip; read it just for the columns that have one.
        let mut defaults: HashMap<String, String> = HashMap::new();
        let identity = |r: &[Option<String>]| r[12].as_deref() == Some("YES");
        let any_default = rows.iter().any(|r| r[10].as_deref().is_some_and(|n| n != "0") && !identity(r));
        // 23ai's copy is a VARCHAR2(4000): a longer default is read whole.
        let cut = rows.iter().any(|r| r[10].as_deref().and_then(|n| n.parse::<i64>().ok()).is_some_and(|n| n > 4000) && !identity(r));
        if (!has_vc && any_default) || cut {
            // `all_tab_cols`: an invisible column is not in `all_tab_columns`.
            let rows = self
                .meta_query_with(
                    &format!(
                        "SELECT c.column_name, c.data_default FROM all_tab_cols c
WHERE c.owner = :1 AND c.table_name = :2 AND c.default_length > 0{not_identity}"
                    ),
                    &[schema, table],
                    tracer,
                )
                .await?;
            for r in rows {
                if let [Some(name), Some(default)] = &r[..] {
                    defaults.insert(name.clone(), default.clone());
                }
            }
        }
        // How an identity is generated, asked only when there is one.
        let mut generations: HashMap<String, String> = HashMap::new();
        if detailed && rows.iter().any(|r| identity(r)) {
            let rows = self
                .meta_query_with(
                    "SELECT column_name, generation_type FROM all_tab_identity_cols WHERE owner = :1 AND table_name = :2",
                    &[schema, table],
                    tracer,
                )
                .await
                .unwrap_or_default();
            for r in rows {
                if let [Some(name), Some(how)] = &r[..] {
                    generations.insert(name.clone(), how.clone());
                }
            }
        }
        Ok(rows
            .into_iter()
            .map(|r| {
                let name = r[0].clone().unwrap_or_default();
                let default = if identity(&r) {
                    Some(match generations.get(&name).map(String::as_str) {
                        Some("ALWAYS") => "GENERATED ALWAYS AS IDENTITY".to_string(),
                        Some(_) if r[14].as_deref() == Some("YES") => "GENERATED BY DEFAULT ON NULL AS IDENTITY".to_string(),
                        Some(_) => "GENERATED BY DEFAULT AS IDENTITY".to_string(),
                        None => "GENERATED AS IDENTITY".to_string(),
                    })
                } else {
                    defaults.remove(&name).or_else(|| r[9].clone())
                };
                let n = |i: usize| r[i].as_deref().and_then(|v| v.parse::<i64>().ok());
                ColumnInfo {
                    primary_key: r[8].as_deref() == Some("Y"),
                    foreign_key: r[11].as_deref() == Some("Y"),
                    data_type: column_type(
                        r[1].as_deref().unwrap_or_default(),
                        n(2),
                        r[3].as_deref() == Some("C"),
                        n(4),
                        n(5),
                        n(6),
                    ),
                    nullable: r[7].as_deref() == Some("Y"),
                    default: default.map(|d| d.trim().to_string()),
                    bind_type: None,
                    // Virtual columns are what Oracle computes itself.
                    generated: r[13].as_deref() == Some("YES"),
                    comment: inspect::comment(r[15].clone()),
                    name,
                }
            })
            .collect())
    }

    // Each part is flat queries, joined here: correlated subqueries per row
    // took ~7 s each for indexes and constraints on podimpl, and every extra
    // query waits its turn on the one metadata session.

    /// The columns (with their key marks and comments), the table's or view's
    /// comment and the optimizer's row count.
    pub(crate) async fn columns_part(
        &self,
        schema: &str,
        name: &str,
        kind: ObjectKind,
        tracer: &Tracer,
    ) -> Result<(Vec<ColumnInfo>, Option<String>, Option<i64>)> {
        let columns = self.read_columns(schema, name, true, tracer).await?;
        let comment = self.table_comment(schema, name, kind, tracer).await?;
        let row_estimate = self
            .meta_query_with("SELECT num_rows FROM all_tables WHERE owner = :1 AND table_name = :2", &[schema, name], tracer)
            .await?
            .into_iter()
            .next()
            .and_then(|r| r.into_iter().next().flatten())
            .and_then(|v| v.parse().ok());
        Ok((columns, comment, row_estimate))
    }

    /// The constraints with their columns, and for foreign keys the columns
    /// they reference.
    pub(crate) async fn constraints_part(&self, schema: &str, name: &str, tracer: &Tracer) -> Result<Vec<ConstraintInfo>> {
        // Constraints with their columns, one row per column.
        // SEARCH_CONDITION_VC is 12.2+; earlier servers only have the LONG column.
        let constraints_sql = |condition: &str| {
            format!(
                "SELECT c.constraint_name, c.constraint_type, c.r_owner, c.r_constraint_name,
       c.delete_rule, c.index_owner, c.index_name, {condition}, cc.column_name
FROM all_constraints c
LEFT JOIN all_cons_columns cc
  ON cc.owner = c.owner AND cc.constraint_name = c.constraint_name AND cc.table_name = c.table_name
WHERE c.owner = :1 AND c.table_name = :2 AND c.constraint_type IN ('P', 'U', 'R', 'C')
ORDER BY DECODE(c.constraint_type, 'P', 0, 'U', 1, 'R', 2, 3), c.constraint_name, cc.position"
            )
        };
        let binds = [schema, name];
        let cons_rows = match self.meta_query_with(&constraints_sql("c.search_condition_vc"), &binds, tracer).await {
            Ok(rows) => rows,
            Err(_) => self.meta_query_with(&constraints_sql("NULL"), &binds, tracer).await?,
        };
        // One row per constraint (as ordered), its columns gathered.
        let mut cons: Vec<Vec<Option<String>>> = Vec::new();
        let mut cons_columns: HashMap<String, Vec<String>> = HashMap::new();
        for mut r in cons_rows {
            let column = r.pop().flatten();
            let constraint = r[0].clone().unwrap_or_default();
            if cons.last().is_none_or(|last| last[0] != r[0]) {
                cons.push(r);
            }
            if let Some(column) = column {
                cons_columns.entry(constraint).or_default().push(column);
            }
        }
        // Referenced keys (owner, constraint) -> (table, columns), only when
        // there are foreign keys.
        let mut referenced: HashMap<(String, String), (String, Vec<String>)> = HashMap::new();
        if cons.iter().any(|r| r[1].as_deref() == Some("R")) {
            for r in self
                .meta_query_with(
                    "SELECT rc.owner, rc.constraint_name, rc.table_name, rc.column_name FROM all_cons_columns rc
WHERE (rc.owner, rc.constraint_name) IN (SELECT c.r_owner, c.r_constraint_name FROM all_constraints c
  WHERE c.owner = :1 AND c.table_name = :2 AND c.constraint_type = 'R')
ORDER BY rc.owner, rc.constraint_name, rc.position",
                    &binds,
                    tracer,
                )
                .await?
            {
                if let [Some(owner), Some(constraint), Some(table), Some(column)] = &r[..] {
                    referenced
                        .entry((owner.clone(), constraint.clone()))
                        .or_insert_with(|| (table.clone(), Vec::new()))
                        .1
                        .push(column.clone());
                }
            }
        }
        let q = |s: &str| quote_ident(s, Engine::Oracle);
        Ok(cons
            .into_iter()
            .filter_map(|r| {
                let name = r[0].clone().unwrap_or_default();
                let columns: Vec<String> = cons_columns.remove(&name).unwrap_or_default();
                let quoted = columns.iter().map(|c| q(c)).collect::<Vec<_>>().join(", ");
                let condition = r[7].clone().unwrap_or_default();
                let (kind, references, on_delete, definition) = match r[1].as_deref() {
                    Some("P") => (ConstraintKind::PrimaryKey, None, None, format!("PRIMARY KEY ({quoted})")),
                    Some("U") => (ConstraintKind::Unique, None, None, format!("UNIQUE ({quoted})")),
                    Some("R") => {
                        let r_owner = r[2].clone().unwrap_or_default();
                        let (table, ref_cols) = referenced
                            .get(&(r_owner.clone(), r[3].clone().unwrap_or_default()))
                            .cloned()
                            .unwrap_or_default();
                        let table = if !r_owner.is_empty() && r_owner != schema {
                            format!("{}.{}", q(&r_owner), q(&table))
                        } else {
                            q(&table)
                        };
                        let references = format!("{table}({})", ref_cols.join(", "));
                        let rule = r[4].clone();
                        let cols: Vec<String> = columns.iter().map(|c| q(c)).collect();
                        let def = inspect::foreign_key_definition(&cols, &references, rule.as_deref());
                        (ConstraintKind::ForeignKey, Some(references), rule, def)
                    }
                    // NOT NULL is shown on the column, not as a constraint.
                    Some("C") if is_not_null_check(&condition) => return None,
                    Some("C") => (ConstraintKind::Check, None, None, format!("CHECK ({condition})")),
                    _ => (ConstraintKind::Other, None, None, String::new()),
                };
                Some(ConstraintInfo { name, kind, columns, definition, references, on_delete })
            })
            .collect())
    }

    /// The indexes with their columns (the primary key's marked) and sizes,
    /// and the table's size including its indexes.
    pub(crate) async fn indexes_part(&self, schema: &str, name: &str, tracer: &Tracer) -> Result<(Vec<IndexInfo>, Option<i64>)> {
        // Indexes with their columns, one row per column; the primary key's
        // index from a materialized WITH, so the constraints need not be read
        // (~1.35 s cold, ~0.4 s warm on podimpl).
        let idx_rows = self
            .meta_query_with(
                "WITH pkx AS (SELECT /*+ MATERIALIZE */ k.index_owner, k.index_name FROM all_constraints k
  WHERE k.owner = :1 AND k.table_name = :2 AND k.constraint_type = 'P')
SELECT i.owner, i.index_name, i.uniqueness, i.index_type,
       (SELECT 'Y' FROM pkx WHERE pkx.index_name = i.index_name AND NVL(pkx.index_owner, i.owner) = i.owner AND ROWNUM = 1),
       ic.column_position, ic.column_name, ic.descend
FROM all_indexes i
LEFT JOIN all_ind_columns ic
  ON ic.index_owner = i.owner AND ic.index_name = i.index_name
 AND ic.table_owner = i.table_owner AND ic.table_name = i.table_name
WHERE i.table_owner = :3 AND i.table_name = :4 AND i.index_type <> 'LOB'
ORDER BY i.index_name, i.owner, ic.column_position",
                &[schema, name, schema, name],
                tracer,
            )
            .await?;
        // A function-based index (DESC columns too) lists hidden SYS_NC…$
        // columns: the expressions come from ALL_IND_EXPRESSIONS, a LONG read
        // only when there is such an index.
        let mut expressions: HashMap<(String, String, String), String> = HashMap::new();
        if idx_rows.iter().any(|r| r[3].as_deref().is_some_and(|t| t.starts_with("FUNCTION-BASED"))) {
            for r in self
                .meta_query_with(
                    "SELECT e.index_owner, e.index_name, e.column_position, e.column_expression FROM all_ind_expressions e
WHERE e.table_owner = :1 AND e.table_name = :2",
                    &[schema, name],
                    tracer,
                )
                .await?
            {
                if let [Some(owner), Some(index), Some(position), Some(expression)] = &r[..] {
                    expressions.insert((owner.clone(), index.clone(), position.clone()), expression.clone());
                }
            }
        }
        let mut idx: Vec<Vec<Option<String>>> = Vec::new();
        let mut idx_columns: HashMap<(String, String), Vec<String>> = HashMap::new();
        for mut r in idx_rows {
            let descend = r.pop().flatten();
            let column = r.pop().flatten();
            let position = r.pop().flatten();
            let key = (r[0].clone().unwrap_or_default(), r[1].clone().unwrap_or_default());
            let expression = position.and_then(|p| expressions.remove(&(key.0.clone(), key.1.clone(), p)));
            if idx.last().is_none_or(|last| last[0] != r[0] || last[1] != r[1]) {
                idx.push(r);
            }
            if let Some(column) = expression.map(|e| index_expression(&e)).or(column) {
                let column = if descend.as_deref() == Some("DESC") { format!("{column} DESC") } else { column };
                idx_columns.entry(key).or_default().push(column);
            }
        }

        // Sizes from USER_SEGMENTS, so only for the user's own table and
        // indexes; looked up by name (with a subquery on USER_INDEXES the
        // query took 1-2 s on podimpl). The table's size includes its indexes.
        let user = self.user.as_str();
        // By name and kind: a table and an index may share a name.
        let mut sizes: HashMap<(String, bool), i64> = HashMap::new();
        let own_indexes: Vec<&str> =
            idx.iter().filter(|r| r[0].as_deref() == Some(user)).filter_map(|r| r[1].as_deref()).collect();
        if schema == user {
            // One placeholder per name: tables with as many indexes share a cursor.
            let segments: Vec<&str> = std::iter::once(name).chain(own_indexes.iter().copied()).collect();
            let placeholders = (1..=segments.len()).map(|i| format!(":{i}")).collect::<Vec<_>>().join(", ");
            for r in self
                .meta_query_with(
                    &format!(
                        "SELECT segment_name, CASE WHEN segment_type LIKE 'INDEX%' THEN 'I' ELSE 'T' END, SUM(bytes) \
                         FROM user_segments WHERE segment_name IN ({placeholders}) \
                         GROUP BY segment_name, CASE WHEN segment_type LIKE 'INDEX%' THEN 'I' ELSE 'T' END"
                    ),
                    &segments,
                    tracer,
                )
                .await?
            {
                if let [Some(segment), Some(kind), Some(bytes)] = &r[..] {
                    if let Ok(bytes) = bytes.parse() {
                        sizes.insert((segment.clone(), kind == "I"), bytes);
                    }
                }
            }
        }
        let table_key = (name.to_string(), false);
        let size_bytes = sizes.contains_key(&table_key).then(|| {
            sizes[&table_key] + own_indexes.iter().filter_map(|i| sizes.get(&(i.to_string(), true))).sum::<i64>()
        });
        let mut indexes: Vec<IndexInfo> = idx
            .into_iter()
            .map(|r| {
                let owner = r[0].clone().unwrap_or_default();
                let name = r[1].clone().unwrap_or_default();
                let key = (owner, name);
                IndexInfo {
                    unique: r[2].as_deref() == Some("UNIQUE"),
                    method: r[3].clone(),
                    columns: idx_columns.remove(&key).unwrap_or_default().join(", "),
                    primary: r[4].as_deref() == Some("Y"),
                    size_bytes: if key.0 == user { sizes.get(&(key.1.clone(), true)).copied() } else { None },
                    name: key.1,
                }
            })
            .collect();
        indexes.sort_by_key(|i| !i.primary);
        Ok((indexes, size_bytes))
    }

    /// `DBMS_METADATA.GET_DDL` without storage clauses, with terminators.
    pub(crate) async fn ddl(&self, schema: &str, name: &str, kind: ObjectKind, tracer: &Tracer) -> Result<String> {
        self.ddl_transforms
            .get_or_try_init(|| async {
                self.meta_exec(
                    "BEGIN
  DBMS_METADATA.SET_TRANSFORM_PARAM(DBMS_METADATA.SESSION_TRANSFORM, 'SEGMENT_ATTRIBUTES', FALSE);
  DBMS_METADATA.SET_TRANSFORM_PARAM(DBMS_METADATA.SESSION_TRANSFORM, 'SQLTERMINATOR', TRUE);
END;",
                    tracer,
                )
                .await
            })
            .await?;
        let object_type = match kind {
            ObjectKind::Table => "TABLE",
            ObjectKind::View => "VIEW",
            ObjectKind::MaterializedView => "MATERIALIZED_VIEW",
        };
        let sql = format!("SELECT DBMS_METADATA.GET_DDL('{object_type}', :1, :2) FROM dual");
        let traced = traced_sql(&sql, &[name, schema]);
        let started = Instant::now();
        let params = [Value::String(name.to_string()), Value::String(schema.to_string())];
        let result = match self.meta.query(&sql, &params).await {
            Ok(r) => r,
            Err(e) => {
                let msg = describe_error(&e);
                tracer.record(Origin::Internal, &traced, started, Err(msg.clone()));
                return Err(anyhow!(msg));
            }
        };
        let value = result.rows.first().and_then(|r| r.get(0)).cloned();
        let text = match value {
            Some(Value::Lob(LobValue::Locator(loc))) => self.meta.read_clob(&loc).await.map_err(|e| anyhow!(describe_error(&e))),
            Some(Value::Lob(LobValue::Inline(b))) => Ok(String::from_utf8_lossy(&b).into_owned()),
            Some(Value::String(s)) => Ok(s),
            Some(v) if !v.is_null() => Ok(v.to_string()),
            _ => Ok(String::new()),
        };
        // A LOB query's one row can come with its cursor still open.
        if result.has_more_rows {
            self.meta.release_cursor(result.cursor_id).await;
        }
        let text = text?;
        tracer.record(Origin::Internal, &traced, started, Ok("1 row".into()));
        Ok(text.trim().to_string())
    }

}

/// The major version of an Oracle version string (`Oracle 19.3.0.0.0` → 19);
/// 0 when unknown.
pub(crate) fn oracle_major(version: &str) -> u32 {
    version.trim_start_matches("Oracle").trim().split('.').next().and_then(|m| m.trim().parse().ok()).unwrap_or(0)
}
