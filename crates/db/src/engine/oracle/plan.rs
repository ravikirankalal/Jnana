//! Oracle: its plan output parsed into a [`Plan`] (moved from `plan.rs`).

#![allow(clippy::module_inception)]

use anyhow::{Result, anyhow};

use crate::Engine;
use crate::plan::{Plan, PlanNode};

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

