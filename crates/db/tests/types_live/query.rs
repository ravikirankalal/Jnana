//! Filters and sorts as the table tab builds them, against what the server
//! answers for the values themselves.
//!
//! Not here: the SQL's shape (`jnana_db::sql::table_query`).

use jnana_db::is_stand_in;
use jnana_db::sql::{Filter, FilterKind, FilterOp, TableQuery, table_query};

use super::read::Shown;
use super::report::{Report, Way, short};
use super::run::Fixture;

/// The ids a table query with `filters` gives.
async fn ids(f: &Fixture<'_>, filters: Vec<Filter>) -> (String, Result<Vec<i64>, String>) {
    let q = TableQuery { filters, sorts: vec![(f.column("id"), false)], limit: None, ..TableQuery::default() };
    let sql = table_query(f.db.session().engine(), &f.target, &q);
    let got = f.db.column(&sql).await.map(|v| v.iter().filter_map(|i| i.parse().ok()).collect());
    (sql, got)
}

/// The ids for which the server says `condition`.
async fn server_ids(f: &Fixture<'_>, condition: &str) -> Result<Vec<i64>, String> {
    let sql = format!("SELECT id FROM {} WHERE {condition} ORDER BY id", f.name());
    f.db.column(&sql).await.map(|v| v.iter().filter_map(|i| i.parse().ok()).collect())
}

/// One filter against the ids wanted.
async fn check(f: &Fixture<'_>, value: &str, filter: Filter, wanted: Vec<i64>, report: &mut Report) {
    let ty = f.ty.label;
    if let Some(problem) = filter.problem() {
        report.cant(ty, Way::Filter, value, format!("ids {wanted:?}"), problem);
        return;
    }
    let (sql, got) = ids(f, vec![filter]).await;
    match got {
        Ok(got) if got == wanted => report.ok(ty, Way::Filter),
        Ok(got) => report.differs(ty, Way::Filter, value, format!("ids {wanted:?}"), format!("ids {got:?} from {}", short(&sql))),
        Err(e) => report.cant(ty, Way::Filter, value, format!("ids {wanted:?}"), format!("{e}: {}", short(&sql))),
    }
}

/// Way e.
pub async fn filters_and_sorts(f: &Fixture<'_>, read: &Shown, report: &mut Report) {
    let ty = f.ty.label;
    let type_name = read.column.type_name.clone();
    let kind = FilterKind::of(&type_name);
    let offered = |op: FilterOp| kind.operators().contains(&Some(op));
    let filter = |op: FilterOp, v: &str| Filter::new(f.column("v"), type_name.clone(), op, v);
    let present: Vec<(i64, &str)> =
        read.values.iter().filter_map(|(id, v)| v.as_deref().filter(|v| !is_stand_in(v)).map(|v| (*id, v))).collect();

    // The server's word for what is NULL: a row of NULL fields is, too.
    match server_ids(f, "v IS NULL").await {
        Ok(wanted) => check(f, "is null", filter(FilterOp::IsNull, ""), wanted, report).await,
        Err(e) => report.trouble.push(format!("{ty}: IS NULL: {e}")),
    }
    if offered(FilterOp::IsTrue) {
        for op in [FilterOp::IsTrue, FilterOp::IsFalse] {
            let word = if op == FilterOp::IsTrue { "true" } else { "false" };
            let wanted = present.iter().filter(|(_, v)| *v == word).map(|(id, _)| *id).collect();
            check(f, op.label(kind), filter(op, ""), wanted, report).await;
        }
    }
    // Is: every value finds its own row and the rows equal to it.
    if offered(FilterOp::Eq) {
        for &(id, v) in &present {
            let condition = (f.spec.same)(f.ty, "v", &f.value_of(id));
            match server_ids(f, &condition).await {
                Ok(wanted) => check(f, &format!("is {}", f.label(id)), filter(FilterOp::Eq, v), wanted, report).await,
                Err(e) => report.notes.push(format!("{ty}: the server can't compare {}: {e}", f.label(id))),
            }
        }
    } else if kind == FilterKind::Unequal {
        // No "is" is offered; a cell's menu still asks for it, by the text.
        for &(id, v) in &present {
            let wanted = present.iter().filter(|(_, other)| *other == v).map(|(i, _)| *i).collect();
            check(f, &format!("filter by value {}", f.label(id)), filter(FilterOp::Eq, v), wanted, report).await;
        }
    }
    // More than, and between, where the server orders the type.
    if offered(FilterOp::Gt) && present.len() > 1 {
        let (mid, v) = present[present.len() / 2];
        if let Ok(wanted) = server_ids(f, &format!("v > {}", f.value_of(mid))).await {
            check(f, &format!("more than {}", f.label(mid)), filter(FilterOp::Gt, v), wanted, report).await;
        }
        let (first, low) = present[0];
        let condition = format!("v BETWEEN {} AND {}", f.value_of(first), f.value_of(mid));
        if let Ok(wanted) = server_ids(f, &condition).await {
            let mut between = filter(FilterOp::Between, low);
            between.value2 = v.to_string();
            check(f, "between", between, wanted, report).await;
        }
    }
    // Contains: the rows whose shown text holds it, in any case.
    if offered(FilterOp::Contains) {
        for &(id, v) in present.iter().filter(|(_, v)| !v.is_empty() && v.len() < 200) {
            let needle = v.to_lowercase();
            let wanted = present.iter().filter(|(_, other)| other.to_lowercase().contains(&needle)).map(|(i, _)| *i).collect();
            check(f, &format!("contains {}", f.label(id)), filter(FilterOp::Contains, v), wanted, report).await;
        }
    }
    // Sorted as the server sorts.
    for desc in [false, true] {
        let q = TableQuery { sorts: vec![(f.column("v"), desc)], limit: None, ..TableQuery::default() };
        let sql = table_query(f.db.session().engine(), &f.target, &q);
        // The same column read the same way: only the order is compared.
        let server = format!("SELECT v FROM {} ORDER BY v{}", f.name(), if desc { " DESC" } else { "" });
        match (f.db.run(&server).await, f.db.run(&sql).await) {
            (Err(_), Err(e)) => report.cant(ty, Way::Sort, if desc { "descending" } else { "ascending" }, "the server can't order it", e),
            (Ok(want), Ok(got)) => {
                let want: Vec<Option<&str>> = (0..want.row_count()).map(|r| want.cell(r, 0)).collect();
                let got: Vec<Option<&str>> = (0..got.row_count()).map(|r| got.cell(r, 1)).collect();
                if want == got {
                    report.ok(ty, Way::Sort);
                } else {
                    report.differs(ty, Way::Sort, if desc { "descending" } else { "ascending" }, short(&format!("{want:?}")), short(&format!("{got:?}")));
                }
            }
            (want, got) => report.cant(ty, Way::Sort, "order", format!("{:?}", want.err()), format!("{:?}", got.err())),
        }
    }
}
