//! Query plans: the server's own plan output (`raw`) plus a tree parsed from it.
//!
//! PostgreSQL `EXPLAIN (FORMAT JSON)`, MySQL/MariaDB `EXPLAIN FORMAT=JSON`
//! (MariaDB `ANALYZE FORMAT=JSON`, MySQL 8 `EXPLAIN ANALYZE` text) and Oracle
//! `PLAN_TABLE` rows. Rows and times of analyzed nodes are totals over all
//! loops (the servers report per-loop averages).

use anyhow::{Context as _, Result, anyhow};
use serde_json::Value;

use super::Engine;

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
    fn new(op: impl Into<String>) -> Self {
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

fn num(v: Option<&Value>) -> Option<f64> {
    match v? {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s.parse().ok(),
        _ => None,
    }
}

fn text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Array(a) => a.iter().map(text).collect::<Vec<_>>().join(", "),
        other => other.to_string(),
    }
}

// ---------------------------------------------------------------------------
// PostgreSQL
// ---------------------------------------------------------------------------

pub(crate) fn parse_postgres(raw: &str, analyzed: bool) -> Result<Plan> {
    let json: Value = serde_json::from_str(raw).context("parsing the PostgreSQL JSON plan")?;
    let top = json.get(0).ok_or_else(|| anyhow!("empty PostgreSQL plan"))?;
    let plan = top.get("Plan").ok_or_else(|| anyhow!("PostgreSQL plan without \"Plan\""))?;
    Ok(Plan {
        engine: Engine::Postgres,
        analyzed,
        raw: serde_json::to_string_pretty(&json).unwrap_or_else(|_| raw.to_string()),
        root: pg_node(plan),
        planning_ms: num(top.get("Planning Time")),
        execution_ms: num(top.get("Execution Time")),
    })
}

fn pg_node(v: &Value) -> PlanNode {
    let mut node = PlanNode::new(v.get("Node Type").map(text).unwrap_or_else(|| "?".into()));
    let mut detail = Vec::new();
    for key in ["Join Type", "Strategy", "Scan Direction"] {
        if let Some(s) = v.get(key).map(text).filter(|s| s != "Inner" && s != "Plain" && s != "Forward") {
            detail.push(s);
        }
    }
    if let Some(rel) = v.get("Relation Name").map(text) {
        let alias = v.get("Alias").map(text).filter(|a| *a != rel);
        detail.push(match alias {
            Some(a) => format!("on {rel} {a}"),
            None => format!("on {rel}"),
        });
    }
    if let Some(cte) = v.get("CTE Name").map(text) {
        detail.push(format!("on {cte}"));
    }
    if let Some(idx) = v.get("Index Name").map(text) {
        detail.push(format!("using {idx}"));
    }
    for key in ["Hash Cond", "Merge Cond", "Index Cond", "Recheck Cond", "Join Filter", "Filter", "Sort Key", "Group Key"] {
        if let Some(s) = v.get(key) {
            detail.push(format!("{key}: {}", text(s)));
        }
    }
    node.detail = detail.join("; ");
    node.est_rows = num(v.get("Plan Rows"));
    node.cost = num(v.get("Total Cost"));
    let loops = num(v.get("Actual Loops")).unwrap_or(1.0);
    node.actual_rows = num(v.get("Actual Rows")).map(|r| r * loops);
    node.time_ms = num(v.get("Actual Total Time")).map(|t| t * loops);
    if let Some(Value::Array(children)) = v.get("Plans") {
        node.children = children.iter().map(pg_node).collect();
    }
    node
}

// ---------------------------------------------------------------------------
// MySQL / MariaDB JSON
// ---------------------------------------------------------------------------

pub(crate) fn parse_mysql_json(raw: &str, analyzed: bool) -> Result<Plan> {
    let json: Value = serde_json::from_str(raw).context("parsing the MySQL JSON plan")?;
    let mut nodes = my_children(&json);
    let root = if nodes.len() == 1 { nodes.remove(0) } else { PlanNode { op: "Plan".into(), children: nodes, ..Default::default() } };
    Ok(Plan {
        engine: Engine::MySql,
        analyzed,
        raw: serde_json::to_string_pretty(&json).unwrap_or_else(|_| raw.to_string()),
        execution_ms: json.get("query_block").and_then(|q| num(q.get("r_total_time_ms"))),
        planning_ms: json.get("query_optimization").and_then(|q| num(q.get("r_total_time_ms"))),
        root,
    })
}

fn humanize(key: &str) -> String {
    match key {
        "query_block" => "Query block".into(),
        "nested_loop" => "Nested loop".into(),
        "filesort" => "Sort".into(),
        "read_sorted_file" => "Read sorted file".into(),
        k => {
            let s = k.replace('_', " ");
            let mut c = s.chars();
            match c.next() {
                Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
                None => s,
            }
        }
    }
}

/// Plan nodes for the structural keys of a JSON object.
fn my_children(v: &Value) -> Vec<PlanNode> {
    let Value::Object(map) = v else { return Vec::new() };
    let mut out = Vec::new();
    for (k, child) in map {
        match (k.as_str(), child) {
            ("query_optimization" | "r_engine_stats" | "cost_info" | "used_columns" | "possible_keys", _) => {}
            ("table", Value::Object(_)) => out.push(my_table(child)),
            (_, Value::Object(_)) => {
                let mut node = PlanNode::new(humanize(k));
                my_fill(&mut node, child);
                node.children = my_children(child);
                if let Some(sel) = child.get("select_id") {
                    node.op = format!("{} #{}", node.op, text(sel));
                }
                out.push(node);
            }
            (_, Value::Array(items)) if items.iter().any(Value::is_object) => {
                let mut node = PlanNode::new(humanize(k));
                for item in items {
                    node.children.extend(my_children(item));
                }
                out.push(node);
            }
            _ => {}
        }
    }
    out
}

/// Costs and timings shared by blocks and tables.
fn my_fill(node: &mut PlanNode, v: &Value) {
    node.cost = num(v.get("cost"))
        .or_else(|| v.get("cost_info").and_then(|c| num(c.get("query_cost")).or_else(|| num(c.get("prefix_cost")))));
    let loops = num(v.get("r_loops")).unwrap_or(1.0);
    node.time_ms = num(v.get("r_total_time_ms"))
        .or_else(|| {
            let t = num(v.get("r_table_time_ms"))?;
            Some(t + num(v.get("r_other_time_ms")).unwrap_or(0.0))
        })
        .map(|t| if v.get("r_total_time_ms").is_some() { t } else { t * 1.0 });
    if let Some(r) = num(v.get("r_rows")) {
        node.actual_rows = Some(r * loops);
    }
    let mut detail = Vec::new();
    for key in ["sort_key", "key", "attached_condition", "index_condition"] {
        if let Some(s) = v.get(key) {
            detail.push(match key {
                "key" => format!("using {}", text(s)),
                "attached_condition" => format!("Filter: {}", text(s)),
                "index_condition" => format!("Index Cond: {}", text(s)),
                _ => format!("Sort Key: {}", text(s)),
            });
        }
    }
    if v.get("using_index").and_then(Value::as_bool) == Some(true) {
        detail.push("covering index".into());
    }
    node.detail = detail.join("; ");
}

fn my_table(v: &Value) -> PlanNode {
    let table = v.get("table_name").map(text).unwrap_or_else(|| "?".into());
    let access = v.get("access_type").map(text).unwrap_or_default();
    let label = match access.as_str() {
        "ALL" => "Full scan".to_string(),
        "range" => "Range scan".into(),
        "ref" | "ref_or_null" => "Index lookup".into(),
        "eq_ref" => "Unique lookup".into(),
        "index" => "Index scan".into(),
        "const" | "system" => "Constant".into(),
        "" => "Table".into(),
        other => other.to_string(),
    };
    let mut node = PlanNode::new(format!("{label} on {table}"));
    my_fill(&mut node, v);
    node.est_rows = num(v.get("rows")).or_else(|| num(v.get("rows_examined_per_scan")));
    node.children = my_children(v);
    node
}

// ---------------------------------------------------------------------------
// MySQL 8 EXPLAIN ANALYZE (tree text)
// ---------------------------------------------------------------------------

/// Parses lines like
/// `-> Filter: (c.id < 100)  (cost=20.1 rows=99) (actual time=0.03..0.09 rows=99 loops=1)`.
pub(crate) fn parse_mysql_tree(raw: &str) -> Result<Plan> {
    let mut stack: Vec<(usize, PlanNode)> = Vec::new();
    let mut roots: Vec<PlanNode> = Vec::new();
    fn attach(stack: &mut Vec<(usize, PlanNode)>, roots: &mut Vec<PlanNode>, depth: usize) {
        while stack.last().is_some_and(|(d, _)| *d >= depth) {
            let (_, node) = stack.pop().unwrap();
            match stack.last_mut() {
                Some((_, parent)) => parent.children.push(node),
                None => roots.push(node),
            }
        }
    }
    for line in raw.lines() {
        let Some(pos) = line.find("-> ") else { continue };
        let depth = pos / 4;
        let body = &line[pos + 3..];
        let (head, stats) = match body.find(" (cost=").or_else(|| body.find(" (actual ")) {
            Some(i) => (body[..i].trim_end(), &body[i..]),
            None => (body.trim_end(), ""),
        };
        let (op, detail) = match head.split_once(": ") {
            Some((op, d)) => (op.to_string(), d.to_string()),
            None => (head.to_string(), String::new()),
        };
        let mut node = PlanNode { op, detail, ..Default::default() };
        let field = |s: &str, key: &str| -> Option<f64> {
            let i = s.find(key)? + key.len();
            let end = s[i..].find(|c: char| !(c.is_ascii_digit() || c == '.' || c == 'e' || c == '+' || c == '-')).map_or(s.len(), |e| i + e);
            s[i..end].parse().ok()
        };
        let (est, actual) = match stats.find("(actual ") {
            Some(i) => (&stats[..i], &stats[i..]),
            None => (stats, ""),
        };
        node.cost = field(est, "cost=");
        node.est_rows = field(est, "rows=");
        if !actual.is_empty() {
            let loops = field(actual, "loops=").unwrap_or(1.0);
            node.actual_rows = field(actual, "rows=").map(|r| r * loops);
            node.time_ms = actual
                .find("actual time=")
                .and_then(|i| {
                    let s = &actual[i + "actual time=".len()..];
                    let s = &s[s.find("..")? + 2..];
                    field(s, "")
                })
                .map(|t| t * loops);
        }
        attach(&mut stack, &mut roots, depth);
        stack.push((depth, node));
    }
    attach(&mut stack, &mut roots, 0);
    let root = match roots.len() {
        0 => return Err(anyhow!("no plan lines in the EXPLAIN ANALYZE output")),
        1 => roots.remove(0),
        _ => PlanNode { op: "Plan".into(), children: roots, ..Default::default() },
    };
    Ok(Plan {
        engine: Engine::MySql,
        analyzed: true,
        raw: raw.to_string(),
        execution_ms: root.time_ms,
        planning_ms: None,
        root,
    })
}

// ---------------------------------------------------------------------------
// Oracle PLAN_TABLE
// ---------------------------------------------------------------------------

/// One PLAN_TABLE row: id, parent_id, operation, options, object_owner,
/// object_name, cardinality, cost, access_predicates, filter_predicates.
pub(crate) fn parse_oracle(rows: &[Vec<Option<String>>], raw: String) -> Result<Plan> {
    struct Row {
        id: i64,
        parent: Option<i64>,
        node: PlanNode,
    }
    let mut items: Vec<Row> = Vec::new();
    for r in rows {
        let g = |i: usize| r.get(i).cloned().flatten();
        let id = g(0).and_then(|s| s.parse().ok()).ok_or_else(|| anyhow!("PLAN_TABLE row without id"))?;
        let op = [g(2), g(3)].into_iter().flatten().collect::<Vec<_>>().join(" ");
        let mut detail = Vec::new();
        if let Some(name) = g(5) {
            detail.push(match g(4) {
                Some(owner) => format!("{owner}.{name}"),
                None => name,
            });
        }
        if let Some(a) = g(8) {
            detail.push(format!("access({a})"));
        }
        if let Some(f) = g(9) {
            detail.push(format!("filter({f})"));
        }
        items.push(Row {
            id,
            parent: g(1).and_then(|s| s.parse().ok()),
            node: PlanNode {
                op,
                detail: detail.join("; "),
                est_rows: g(6).and_then(|s| s.parse().ok()),
                cost: g(7).and_then(|s| s.parse().ok()),
                ..Default::default()
            },
        });
    }
    // Children have larger ids than their parent: attach from the end.
    items.sort_by_key(|r| r.id);
    while items.len() > 1 {
        let last = items.pop().unwrap();
        let parent = last.parent.and_then(|p| items.iter_mut().find(|r| r.id == p));
        match parent {
            Some(p) => p.node.children.insert(0, last.node),
            None => return Err(anyhow!("PLAN_TABLE row {} has no parent", last.id)),
        }
    }
    let root = items.pop().map(|r| r.node).ok_or_else(|| anyhow!("empty Oracle plan"))?;
    Ok(Plan { engine: Engine::Oracle, analyzed: false, raw, root, planning_ms: None, execution_ms: None })
}

/// Whether `stmt` only reads (so EXPLAIN ANALYZE cannot change data).
/// Conservative: any data-changing keyword outside strings and comments counts.
pub(crate) fn is_read_only(stmt: &str, engine: Engine) -> bool {
    use super::sql::{TokenKind, tokenize};
    let words: Vec<String> = tokenize(stmt, engine)
        .into_iter()
        .filter(|t| matches!(t.kind, TokenKind::Keyword | TokenKind::Ident | TokenKind::Function | TokenKind::Type))
        .map(|t| stmt[t.start..t.end].to_ascii_uppercase())
        .collect();
    matches!(words.first().map(String::as_str), Some("SELECT" | "WITH" | "VALUES" | "TABLE"))
        && !words.iter().any(|w| {
            matches!(
                w.as_str(),
                "INSERT" | "UPDATE" | "DELETE" | "MERGE" | "UPSERT" | "REPLACE" | "CREATE" | "DROP" | "ALTER" | "TRUNCATE"
                    | "CALL" | "INTO" | "LOCK" | "GRANT" | "REVOKE"
            )
        })
}

#[cfg(test)]
mod tests {
    use super::*;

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
