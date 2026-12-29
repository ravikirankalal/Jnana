//! MySQL: its plan output parsed into a [`Plan`] (moved from `plan.rs`).

#![allow(clippy::module_inception)]

use anyhow::{Context as _, Result, anyhow};
use serde_json::Value;

use crate::Engine;
use crate::plan::{Plan, PlanNode, num, text};

// ---------------------------------------------------------------------------
// MySQL / MariaDB JSON
// ---------------------------------------------------------------------------

pub(crate) fn parse_mysql_json(raw: &str, analyzed: bool) -> Result<Plan> {
    let json: Value = serde_json::from_str(raw).context("parsing the MySQL JSON plan")?;
    // MySQL's second JSON format (`operation`, `inputs`), the default in
    // newer servers, under `query_plan` or on its own.
    let second = json.get("query_plan").unwrap_or(&json);
    let mut nodes = if second.get("operation").is_some() { vec![my_operation(second)] } else { my_children(&json) };
    let root = match nodes.len() {
        1 => nodes.remove(0),
        // A format not known here is never shown as an empty plan.
        0 => PlanNode::new("This server’s plan format isn’t read: see the plan’s text"),
        _ => PlanNode { op: "Plan".into(), children: nodes, ..Default::default() },
    };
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

/// A node of the second format: what it does in `operation` (`Filter: …`),
/// what feeds it in `inputs`.
fn my_operation(v: &Value) -> PlanNode {
    let operation = v.get("operation").map(text).unwrap_or_default();
    let (op, detail) = match operation.split_once(": ") {
        Some((op, detail)) => (op.to_string(), detail.to_string()),
        None => (operation, String::new()),
    };
    let mut node = PlanNode { op, detail, ..Default::default() };
    let loops = num(v.get("actual_loops")).unwrap_or(1.0);
    node.cost = num(v.get("estimated_total_cost"));
    node.est_rows = num(v.get("estimated_rows"));
    node.actual_rows = num(v.get("actual_rows")).map(|r| r * loops);
    node.time_ms = num(v.get("actual_last_row_ms")).map(|t| t * loops);
    if let Some(inputs) = v.get("inputs").and_then(Value::as_array) {
        node.children = inputs.iter().map(my_operation).collect();
    }
    node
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
        });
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
    // MySQL 8.0 analyzes only what its iterator executor runs: not a write,
    // which it doesn't run either.
    if raw.contains("not executable by iterator executor") {
        return Err(anyhow!(
            "This server can’t Explain Analyze this statement: nothing was run or measured. Explain shows its plan without running it."
        ));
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

