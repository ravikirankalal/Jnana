//! PostgreSQL: its plan output parsed into a [`Plan`] (moved from `plan.rs`).

#![allow(clippy::module_inception)]

use anyhow::{Context as _, Result, anyhow};
use serde_json::Value;

use crate::Engine;
use crate::plan::{Plan, PlanNode, num, text};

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

