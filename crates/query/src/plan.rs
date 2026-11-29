//! The Plan output: a statement's execution plan as an indented tree in a
//! table (operation, estimated vs actual rows, cost, time).
//!
//! Built against the D11 contract (`jnana_db::Plan { raw, root: PlanNode }`);
//! until that lands, [`PlanNode`] here mirrors it, and the conversion from
//! the database type is a field-for-field copy.

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::component::table::{Column, TableDelegate, TableState};
use gpui_kit::{
    App, Context, FontWeight, IntoElement, ParentElement as _, SharedString, Styled as _, Window, div,
    prelude::FluentBuilder as _, rems,
};
use gpui_kit::component::h_flex;
use jnana_db::fmt;

/// One plan operation, as the contract defines it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PlanNode {
    pub op: String,
    pub detail: String,
    pub est_rows: Option<f64>,
    pub actual_rows: Option<f64>,
    pub cost: Option<f64>,
    pub time_ms: Option<f64>,
    pub children: Vec<PlanNode>,
}

/// An estimate this many times off the actual row count is flagged.
const MISESTIMATE_FACTOR: f64 = 10.0;

/// A plan node placed in the flattened tree.
#[derive(Debug, Clone, PartialEq)]
pub struct PlanRow {
    pub depth: usize,
    pub node: PlanNode,
}

/// Depth-first, parents before children, as plans are read.
pub fn flatten(root: &PlanNode) -> Vec<PlanRow> {
    fn walk(node: &PlanNode, depth: usize, out: &mut Vec<PlanRow>) {
        out.push(PlanRow { depth, node: PlanNode { children: Vec::new(), ..node.clone() } });
        for child in &node.children {
            walk(child, depth + 1, out);
        }
    }
    let mut out = Vec::new();
    walk(root, 0, &mut out);
    out
}

/// True when the estimate and the actual count differ by 10× or more.
pub fn misestimated(est: Option<f64>, actual: Option<f64>) -> bool {
    match (est, actual) {
        (Some(e), Some(a)) => {
            let (e, a) = (e.max(1.0), a.max(1.0));
            e / a >= MISESTIMATE_FACTOR || a / e >= MISESTIMATE_FACTOR
        }
        _ => false,
    }
}

fn rows(n: Option<f64>) -> String {
    n.map(|n| fmt::count(n.round().max(0.0) as u64)).unwrap_or_default()
}

fn number(n: Option<f64>) -> String {
    n.map(|n| if n >= 100.0 { format!("{n:.0}") } else { format!("{n:.2}") }).unwrap_or_default()
}

fn millis(n: Option<f64>) -> String {
    n.map(|ms| fmt::duration(std::time::Duration::from_secs_f64(ms.max(0.0) / 1000.0))).unwrap_or_default()
}

/// Title, key and width in rem of each column.
const COLUMNS: [(&str, &str, f32); 5] = [
    ("Operation", "op", 32.),
    ("Est. rows", "est", 6.),
    ("Actual rows", "actual", 7.),
    ("Cost", "cost", 6.),
    ("Time", "time", 6.),
];

pub struct PlanGrid {
    rows: Vec<PlanRow>,
    analyzed: bool,
}

impl PlanGrid {
    pub fn new(root: &PlanNode) -> Self {
        let rows = flatten(root);
        let analyzed = rows.iter().any(|r| r.node.actual_rows.is_some() || r.node.time_ms.is_some());
        Self { rows, analyzed }
    }

    fn text(&self, row: usize, col: usize) -> String {
        let Some(r) = self.rows.get(row) else { return String::new() };
        let n = &r.node;
        match col {
            0 if n.detail.is_empty() => n.op.clone(),
            0 => format!("{} — {}", n.op, n.detail),
            1 => rows(n.est_rows),
            2 => rows(n.actual_rows),
            3 => number(n.cost),
            _ => millis(n.time_ms),
        }
    }
}

impl TableDelegate for PlanGrid {
    fn columns_count(&self, _: &App) -> usize {
        if self.analyzed { COLUMNS.len() } else { 3 }
    }

    fn rows_count(&self, _: &App) -> usize {
        self.rows.len()
    }

    fn column(&self, col_ix: usize, cx: &App) -> Column {
        let (name, key, width) = COLUMNS[self.source_col(col_ix)];
        let rem = cx.theme().font_size;
        Column::new(key, name).width(rem * width).movable(false).when(col_ix > 0, |c| c.text_right())
    }

    fn render_th(&mut self, col_ix: usize, _: &mut Window, _: &mut Context<TableState<Self>>) -> impl IntoElement {
        div()
            .w_full()
            .text_xs()
            .font_weight(FontWeight::SEMIBOLD)
            .when(col_ix > 0, |this| this.text_right())
            .child(COLUMNS[self.source_col(col_ix)].0)
    }

    fn render_td(&mut self, row_ix: usize, col_ix: usize, _: &mut Window, cx: &mut Context<TableState<Self>>) -> impl IntoElement {
        let theme = cx.theme();
        let Some(r) = self.rows.get(row_ix) else { return div().into_any_element() };
        let col = self.source_col(col_ix);
        if col == 0 {
            return h_flex()
                .w_full()
                .min_w_0()
                .gap_2()
                .pl(rems(1.25 * r.depth as f32))
                .child(div().flex_none().font_weight(FontWeight::MEDIUM).child(SharedString::from(r.node.op.clone())))
                .child(
                    div()
                        .truncate()
                        .font_family(theme.mono_font_family.clone())
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(SharedString::from(r.node.detail.clone())),
                )
                .into_any_element();
        }
        let off = col == 2 && misestimated(r.node.est_rows, r.node.actual_rows);
        div()
            .w_full()
            .text_right()
            .font_family(theme.mono_font_family.clone())
            .when(off, |this| this.text_color(theme.warning))
            .child(SharedString::from(self.text(row_ix, col)))
            .into_any_element()
    }

    fn cell_label(&self, row_ix: usize, col_ix: usize, _: &App) -> Option<SharedString> {
        let col = self.source_col(col_ix);
        let text = self.text(row_ix, col);
        let r = self.rows.get(row_ix)?;
        Some(match col {
            0 => format!("Level {}: {text}", r.depth + 1).into(),
            2 if misestimated(r.node.est_rows, r.node.actual_rows) => format!("{text}, estimate off by 10× or more").into(),
            _ => text.into(),
        })
    }

    fn cell_text(&self, row_ix: usize, col_ix: usize, _: &App) -> String {
        self.text(row_ix, self.source_col(col_ix))
    }
}

impl PlanGrid {
    /// Table column → column in [`COLUMNS`]: a plain EXPLAIN has no actual
    /// rows or time, so it shows Operation, Est. rows, Cost.
    fn source_col(&self, col_ix: usize) -> usize {
        if self.analyzed {
            col_ix
        } else {
            [0, 1, 3][col_ix.min(2)]
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node(op: &str, children: Vec<PlanNode>) -> PlanNode {
        PlanNode { op: op.into(), children, ..Default::default() }
    }

    #[test]
    fn flattens_depth_first() {
        let plan = node("Hash Join", vec![node("Seq Scan", vec![]), node("Hash", vec![node("Index Scan", vec![])])]);
        let rows: Vec<_> = flatten(&plan).into_iter().map(|r| (r.depth, r.node.op)).collect();
        assert_eq!(
            rows,
            [(0, "Hash Join".to_string()), (1, "Seq Scan".into()), (1, "Hash".into()), (2, "Index Scan".into())]
        );
    }

    #[test]
    fn misestimates() {
        assert!(misestimated(Some(10.0), Some(1000.0)));
        assert!(misestimated(Some(5000.0), Some(1.0)));
        assert!(!misestimated(Some(100.0), Some(300.0)));
        assert!(!misestimated(Some(0.0), Some(5.0)));
        assert!(!misestimated(None, Some(5.0)));
    }

    #[test]
    fn plain_explain_hides_actuals() {
        let plain = PlanGrid::new(&PlanNode { op: "Seq Scan".into(), est_rows: Some(1200.0), cost: Some(35.5), ..Default::default() });
        assert!(!plain.analyzed);
        assert_eq!((0..3).map(|c| plain.source_col(c)).collect::<Vec<_>>(), [0, 1, 3]);
        assert_eq!(plain.text(0, 1), "1,200");
        assert_eq!(plain.text(0, 3), "35.50");
        let analyzed = PlanGrid::new(&PlanNode { op: "Seq Scan".into(), actual_rows: Some(3.0), time_ms: Some(1.5), ..Default::default() });
        assert!(analyzed.analyzed);
        assert_eq!(analyzed.text(0, 4), "1.50 ms");
    }
}
