//! Reading a value: what is shown, the literal Jnana writes for it read back
//! by the server, and the type's name.
//!
//! Not here: writing by edits (`write`), export (`out`).

use jnana_db::{Column, MetaRequest, is_unshown};

use super::report::{Report, Way, short, shown as quoted};
use super::run::Fixture;

/// The rows as Jnana shows them.
pub struct Shown {
    pub column: Column,
    pub values: Vec<(i64, Option<String>)>,
}

impl Shown {
    pub fn value(&self, id: i64) -> Option<&str> {
        self.values.iter().find(|(i, _)| *i == id).and_then(|(_, v)| v.as_deref())
    }
}

/// Way a: the cell against the server's own text of the value.
pub async fn shown(f: &Fixture<'_>, variant: &str, report: &mut Report) -> Option<Shown> {
    let ty = f.ty.label;
    let sql = format!("SELECT id, v, {} AS server_text FROM {} ORDER BY id", f.text("v"), f.name());
    let rs = match f.db.run(&sql).await {
        Ok(rs) if rs.columns.len() == 3 => rs,
        Ok(_) => {
            report.cant(ty, Way::Shown, variant, "rows", "no result");
            return None;
        }
        Err(e) => {
            report.cant(ty, Way::Shown, variant, "rows", e);
            return None;
        }
    };
    let mut values = Vec::new();
    for r in 0..rs.row_count() {
        let id: i64 = rs.cell(r, 0).and_then(|i| i.parse().ok()).unwrap_or(-1);
        let (got, want) = (rs.cell(r, 1), rs.cell(r, 2));
        let value = format!("{} ({variant})", f.label(id));
        if got == want {
            report.ok(ty, Way::Shown);
        } else if got.is_some_and(|g| is_unshown(g) || (g.starts_with("0x") && g.ends_with('…'))) {
            report.cant(ty, Way::Shown, &value, quoted(want), quoted(got));
        } else {
            report.differs(ty, Way::Shown, &value, quoted(want), quoted(got));
        }
        values.push((id, got.map(str::to_string)));
    }
    Some(Shown { column: rs.columns[1].clone(), values })
}

/// Way b: the literal written for the shown text is, to the server, the same
/// value.
pub async fn literals(f: &Fixture<'_>, variant: &str, read: &Shown, report: &mut Report) {
    let ty = f.ty.label;
    let session = f.db.session();
    let dialect = session.engine().dialect();
    let style = session.literal_style();
    let checks: Vec<(i64, String, String)> = read
        .values
        .iter()
        .filter(|(_, v)| !v.as_deref().is_some_and(is_unshown))
        .map(|(id, v)| {
            let literal = dialect.literal(&read.column.type_name, v.as_deref(), style);
            let condition = match v {
                Some(_) => (f.spec.same)(f.ty, "v", &literal),
                None => "v IS NULL".to_string(),
            };
            let sql = format!("SELECT id, CASE WHEN {condition} THEN 1 ELSE 0 END FROM {} WHERE id = {id}", f.name());
            (*id, literal, sql)
        })
        .collect();
    // All at once; one by one only when one of them is refused.
    let all = checks.iter().map(|c| c.2.clone()).collect::<Vec<_>>().join("\nUNION ALL\n");
    let batch = f.db.run(&all).await.ok();
    for (id, literal, sql) in &checks {
        let value = format!("{} ({variant})", f.label(*id));
        let same = match &batch {
            Some(rs) => Ok((0..rs.row_count())
                .find(|r| rs.cell(*r, 0) == Some(id.to_string().as_str()))
                .is_some_and(|r| rs.cell(r, 1) == Some("1"))),
            None => f.db.run(sql).await.map(|rs| rs.cell(0, 1) == Some("1")),
        };
        match same {
            Ok(true) => report.ok(ty, Way::Literal),
            Ok(false) => report.differs(ty, Way::Literal, &value, "a different value", short(literal)),
            Err(e) => report.cant(ty, Way::Literal, &value, e, short(literal)),
        }
    }
}

/// Way f: the name in Table details and Edit schema against the server's own,
/// and the grid header's (which carries no length or precision).
pub async fn names(f: &Fixture<'_>, read: &Shown, report: &mut Report) {
    let ty = f.ty.label;
    let sql = (f.spec.column_type)(&f.target.schema, &f.target.name, "v");
    let (full, bare) = match f.db.run(&sql).await {
        Ok(rs) if rs.row_count() == 1 => (rs.cell(0, 0).unwrap_or_default().to_string(), rs.cell(0, 1).unwrap_or_default().to_string()),
        other => {
            report.trouble.push(format!("{ty}: the column's type: {:?}", other.map(|r| r.row_count())));
            return;
        }
    };
    match f.db.conn.list_columns(&f.target.schema, &f.target.name, MetaRequest::soon()).await {
        Ok(columns) => match columns.iter().find(|c| c.name.eq_ignore_ascii_case("v")) {
            Some(c) if (f.spec.name_is)(&full, &c.data_type) => report.ok(ty, Way::Name),
            Some(c) => report.differs(ty, Way::Name, "details", full.clone(), c.data_type.clone()),
            None => report.differs(ty, Way::Name, "details", full.clone(), "no column"),
        },
        Err(e) => report.cant(ty, Way::Name, "details", full.clone(), e.to_string()),
    }
    match f.db.conn.table_schema(&f.target.schema, &f.target.name, MetaRequest::now(None)).await {
        Ok(table) => match table.columns.iter().find(|c| c.name.eq_ignore_ascii_case("v")) {
            Some(c) if (f.spec.name_is)(&full, &c.type_sql) => report.ok(ty, Way::Name),
            Some(c) => report.differs(ty, Way::Name, "edit schema", full.clone(), c.type_sql.clone()),
            None => report.differs(ty, Way::Name, "edit schema", full.clone(), "no column"),
        },
        Err(e) => report.cant(ty, Way::Name, "edit schema", full.clone(), e.to_string()),
    }
    if (f.spec.grid_name_is)(&read.column.type_name, &bare) {
        report.ok(ty, Way::Grid);
    } else {
        report.differs(ty, Way::Grid, "header", full, read.column.type_name.clone());
    }
}
