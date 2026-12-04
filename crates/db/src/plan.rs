//! Query plans: the server's own plan output (`raw`) plus a tree parsed from it.
//!
//! PostgreSQL `EXPLAIN (FORMAT JSON)`, MySQL/MariaDB `EXPLAIN FORMAT=JSON`
//! (MariaDB `ANALYZE FORMAT=JSON`, MySQL 8 `EXPLAIN ANALYZE` text) and Oracle
//! `PLAN_TABLE` rows. Rows and times of analyzed nodes are totals over all
//! loops (the servers report per-loop averages).

use serde_json::Value;

use super::Engine;

#[cfg(test)]
use crate::engine::mysql::plan::{parse_mysql_json, parse_mysql_tree};
pub(crate) use crate::engine::oracle::plan::parse_oracle;
#[cfg(test)]
use crate::engine::postgres::plan::parse_postgres;

#[derive(Debug, Clone, PartialEq)]
pub struct Plan {
    pub engine: Engine,
    /// The statement was executed to measure the plan (EXPLAIN ANALYZE).
    pub analyzed: bool,
    /// The plan exactly as the server returned it.
    pub raw: String,
    pub root: PlanNode,
    pub planning_ms: Option<f64>,
    pub execution_ms: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct PlanNode {
    /// Operation, e.g. "Seq Scan", "Hash Join", "Range scan", "TABLE ACCESS FULL".
    pub op: String,
    /// Object, index, conditions, sort keys..., in the server's words.
    pub detail: String,
    /// Planner's estimate of rows produced (per execution of the node).
    pub est_rows: Option<f64>,
    /// Measured rows, all loops (analyze only).
    pub actual_rows: Option<f64>,
    /// Planner cost in the engine's own units (not comparable across engines).
    pub cost: Option<f64>,
    /// Measured time in milliseconds, all loops (analyze only).
    pub time_ms: Option<f64>,
    pub children: Vec<PlanNode>,
}

impl PlanNode {
    pub(crate) fn new(op: impl Into<String>) -> Self {
        Self { op: op.into(), ..Default::default() }
    }

    /// This node and all descendants, depth first.
    pub fn iter(&self) -> Vec<&PlanNode> {
        let mut out = vec![self];
        for c in &self.children {
            out.extend(c.iter());
        }
        out
    }
}

pub(crate) fn num(v: Option<&Value>) -> Option<f64> {
    match v? {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s.parse().ok(),
        _ => None,
    }
}

pub(crate) fn text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Array(a) => a.iter().map(text).collect::<Vec<_>>().join(", "),
        other => other.to_string(),
    }
}

/// Whether `stmt` only reads (so EXPLAIN ANALYZE cannot change data).
/// Conservative: any data-changing keyword outside strings and comments counts.
pub fn is_read_only(stmt: &str, engine: Engine) -> bool {
    use super::sql::{TokenKind, tokenize};
    let words: Vec<String> = tokenize(stmt, engine)
        .into_iter()
        .filter(|t| matches!(t.kind, TokenKind::Keyword | TokenKind::Ident | TokenKind::Function | TokenKind::Type))
        .map(|t| stmt[t.start..t.end].to_ascii_uppercase())
        .collect();
    // The text actually sent wraps the statement (`EXPLAIN (ANALYZE, …)`,
    // `EXPLAIN ANALYZE`, MariaDB's `ANALYZE FORMAT=JSON`): what counts is the
    // statement it plans. A leading ANALYZE is a wrapper only right before
    // a plannable statement (after an optional FORMAT=…): `ANALYZE TABLE t`
    // and PostgreSQL's `ANALYZE t` update statistics, and are not reads.
    let start = match words.first().map(String::as_str) {
        Some("EXPLAIN") => words.iter().position(|w| is_statement_start(w)).unwrap_or(words.len()),
        Some("ANALYZE") => {
            let at = if words.get(1).is_some_and(|w| w == "FORMAT") { 3 } else { 1 };
            match words.get(at).map(String::as_str) {
                Some(w) if w != "TABLE" && is_statement_start(w) => at,
                _ => return false,
            }
        }
        _ => 0,
    };
    let words = &words[start..];
    matches!(words.first().map(String::as_str), Some("SELECT" | "WITH" | "VALUES" | "TABLE"))
        && !words.iter().any(|w| {
            matches!(
                w.as_str(),
                "INSERT" | "UPDATE" | "DELETE" | "MERGE" | "UPSERT" | "CREATE" | "DROP" | "ALTER" | "TRUNCATE"
                    | "CALL" | "INTO" | "LOCK" | "GRANT" | "REVOKE"
            )
        })
}

/// A keyword a statement can start with (after an EXPLAIN wrapper).
fn is_statement_start(w: &str) -> bool {
    matches!(
        w,
        "SELECT" | "WITH" | "VALUES" | "TABLE" | "INSERT" | "UPDATE" | "DELETE" | "MERGE" | "UPSERT" | "REPLACE" | "CREATE"
            | "DROP" | "ALTER" | "TRUNCATE" | "CALL" | "LOCK" | "GRANT" | "REVOKE"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_explain_wrapper_is_read_through() {
        // What `exec` re-checks is the text sent, wrapper included.
        assert!(is_read_only("EXPLAIN (ANALYZE, BUFFERS, FORMAT JSON) SELECT id FROM customers LIMIT 3", Engine::Postgres));
        assert!(is_read_only("EXPLAIN ANALYZE SELECT id FROM customers", Engine::MySql));
        assert!(is_read_only("ANALYZE FORMAT=JSON SELECT id FROM customers", Engine::MySql));
        assert!(!is_read_only("EXPLAIN (ANALYZE, FORMAT JSON) DELETE FROM customers WHERE 1 = 0", Engine::Postgres));
        assert!(!is_read_only("EXPLAIN ANALYZE UPDATE t SET a = 1", Engine::MySql));
        assert!(!is_read_only("EXPLAIN", Engine::Postgres));
        assert!(is_read_only("ANALYZE FORMAT=JSON SELECT 1", Engine::MySql));
        assert!(is_read_only("EXPLAIN ANALYZE SELECT 1", Engine::MySql));
        assert!(is_read_only("EXPLAIN ANALYZE SELECT 1", Engine::Postgres));
        // Maintenance, not a wrapper: statistics are written and locks taken.
        assert!(!is_read_only("ANALYZE TABLE t", Engine::MySql));
        assert!(!is_read_only("ANALYZE FORMAT=JSON TABLE t", Engine::MySql));
        assert!(!is_read_only("ANALYZE t", Engine::Postgres));
        assert!(!is_read_only("ANALYZE VERBOSE t", Engine::Postgres));
        assert!(!is_read_only("ANALYZE", Engine::Postgres));
    }

    #[test]
    fn postgres_json() {
        let raw = r#"[{"Plan": {"Node Type": "Hash Join", "Join Type": "Inner", "Startup Cost": 1.0,
            "Total Cost": 120.5, "Plan Rows": 99, "Actual Rows": 99, "Actual Loops": 1, "Actual Total Time": 2.5,
            "Hash Cond": "(o.customer_id = c.id)",
            "Plans": [
              {"Node Type": "Seq Scan", "Relation Name": "orders", "Alias": "o", "Total Cost": 80.0, "Plan Rows": 1000,
               "Actual Rows": 500, "Actual Loops": 2, "Actual Total Time": 0.5, "Filter": "(total > 0)"},
              {"Node Type": "Index Scan", "Relation Name": "customers", "Alias": "customers", "Index Name": "customers_pkey",
               "Total Cost": 8.3, "Plan Rows": 1, "Index Cond": "(id < 100)"}
            ]}, "Planning Time": 0.2, "Execution Time": 2.9}]"#;
        let p = parse_postgres(raw, true).unwrap();
        assert_eq!(p.root.op, "Hash Join");
        assert_eq!(p.root.detail, "Hash Cond: (o.customer_id = c.id)");
        assert_eq!((p.root.cost, p.root.est_rows, p.root.actual_rows), (Some(120.5), Some(99.0), Some(99.0)));
        let scan = &p.root.children[0];
        assert_eq!(scan.detail, "on orders o; Filter: (total > 0)");
        assert_eq!((scan.actual_rows, scan.time_ms), (Some(1000.0), Some(1.0)));
        assert_eq!(p.root.children[1].detail, "on customers; using customers_pkey; Index Cond: (id < 100)");
        assert_eq!((p.planning_ms, p.execution_ms), (Some(0.2), Some(2.9)));
        assert_eq!(p.root.iter().len(), 3);
    }

    #[test]
    fn mariadb_json() {
        let raw = r#"{"query_block": {"select_id": 1, "filesort": {"sort_key": "count(0)", "temporary_table": {
            "nested_loop": [
              {"table": {"table_name": "c", "access_type": "range", "key": "PRIMARY", "rows": 99, "filtered": 100,
                         "attached_condition": "c.`id` < 100"}},
              {"table": {"table_name": "o", "access_type": "ref", "key": "customer_id", "rows": 1, "using_index": true}}
            ]}}}}"#;
        let p = parse_mysql_json(raw, false).unwrap();
        assert_eq!(p.root.op, "Query block #1");
        let sort = &p.root.children[0];
        assert_eq!((sort.op.as_str(), sort.detail.as_str()), ("Sort", "Sort Key: count(0)"));
        let nl = &sort.children[0].children[0];
        assert_eq!(nl.op, "Nested loop");
        assert_eq!(nl.children[0].op, "Range scan on c");
        assert_eq!(nl.children[0].detail, "using PRIMARY; Filter: c.`id` < 100");
        assert_eq!(nl.children[0].est_rows, Some(99.0));
        assert_eq!(nl.children[1].detail, "using customer_id; covering index");
    }

    #[test]
    fn mariadb_analyze_json() {
        let raw = r#"{"query_optimization": {"r_total_time_ms": 0.09}, "query_block": {"select_id": 1, "r_loops": 1,
            "r_total_time_ms": 0.043, "nested_loop": [{"table": {"table_name": "customers", "access_type": "range",
            "r_loops": 2, "rows": 9, "r_rows": 4.5, "r_table_time_ms": 0.02, "r_other_time_ms": 0.01}}]}}"#;
        let p = parse_mysql_json(raw, true).unwrap();
        assert_eq!((p.planning_ms, p.execution_ms), (Some(0.09), Some(0.043)));
        let t = &p.root.children[0].children[0];
        assert_eq!(t.actual_rows, Some(9.0));
        assert!((t.time_ms.unwrap() - 0.03).abs() < 1e-9);
    }

    #[test]
    fn mysql_tree() {
        let raw = "-> Sort: count(0)  (actual time=0.5..0.6 rows=8 loops=1)\n    -> Table scan on <temporary>  (actual time=0.4..0.41 rows=8 loops=1)\n        -> Nested loop inner join  (cost=45.1 rows=99) (actual time=0.03..0.3 rows=99 loops=1)\n            -> Filter: (c.id < 100)  (cost=20.1 rows=99) (actual time=0.02..0.09 rows=99 loops=1)\n                -> Index range scan on c using PRIMARY  (cost=20.1 rows=99) (actual time=0.02..0.07 rows=99 loops=1)\n            -> Covering index lookup on o using customer_id (customer_id=c.id)  (cost=0.25 rows=1) (actual time=0.002..0.002 rows=1 loops=99)\n";
        let p = parse_mysql_tree(raw).unwrap();
        assert_eq!((p.root.op.as_str(), p.root.detail.as_str()), ("Sort", "count(0)"));
        let nl = &p.root.children[0].children[0];
        assert_eq!((nl.op.as_str(), nl.cost, nl.est_rows), ("Nested loop inner join", Some(45.1), Some(99.0)));
        assert_eq!(nl.children.len(), 2);
        assert_eq!(nl.children[0].children[0].op, "Index range scan on c using PRIMARY");
        let lookup = &nl.children[1];
        assert_eq!(lookup.actual_rows, Some(99.0));
        assert!((lookup.time_ms.unwrap() - 0.198).abs() < 1e-9);
    }

    #[test]
    fn oracle_rows() {
        let s = |v: &str| Some(v.to_string());
        let rows = vec![
            vec![s("0"), None, s("SELECT STATEMENT"), None, None, None, s("4"), s("5"), None, None],
            vec![s("1"), s("0"), s("HASH"), s("GROUP BY"), None, None, s("4"), s("5"), None, None],
            vec![s("2"), s("1"), s("TABLE ACCESS"), s("FULL"), s("JNANA"), s("CUSTOMERS"), s("20000"), s("4"), None, s("\"BALANCE\">0")],
        ];
        let p = parse_oracle(&rows, "raw".into()).unwrap();
        assert_eq!(p.root.op, "SELECT STATEMENT");
        let full = &p.root.children[0].children[0];
        assert_eq!(full.op, "TABLE ACCESS FULL");
        assert_eq!(full.detail, "JNANA.CUSTOMERS; filter(\"BALANCE\">0)");
        assert_eq!(full.est_rows, Some(20000.0));
    }

    #[test]
    fn read_only_detection() {
        assert!(is_read_only("select * from t where note = 'delete me'", Engine::Postgres));
        assert!(is_read_only("WITH x AS (SELECT 1) SELECT * FROM x", Engine::Postgres));
        assert!(!is_read_only("WITH d AS (DELETE FROM t RETURNING *) SELECT * FROM d", Engine::Postgres));
        assert!(!is_read_only("UPDATE t SET a = 1", Engine::MySql));
        assert!(!is_read_only("SELECT * INTO new_t FROM t", Engine::Postgres));
    }
}
