//! Export: SQL INSERT run again on the server, CSV and JSON parsed and
//! compared with what was shown.
//!
//! Not here: how a file is written (`jnana_query`).

use std::sync::Arc;

use jnana_db::{ResultSet, ValueKind};
use jnana_query::{ExportFormat, ResultRows};

use super::report::{Report, Way, short, shown as quoted};
use super::run::Fixture;

/// id and v of the original rows, as the grid holds them.
async fn originals(f: &Fixture<'_>, way: Way, report: &mut Report) -> Option<ResultSet> {
    match f.db.run(&format!("SELECT id, v FROM {} WHERE id < 1000 ORDER BY id", f.name())).await {
        Ok(rs) if rs.columns.len() == 2 => Some(rs),
        other => {
            report.cant(f.ty.label, way, "all", "rows", format!("{:?}", other.map(|r| r.row_count())));
            None
        }
    }
}

fn result_rows(f: &Fixture<'_>, rs: &ResultSet, table: &str) -> ResultRows {
    let order = (0..rs.row_count()).collect();
    ResultRows::new(rs.columns.clone(), Arc::new(rs.cells.clone()), Arc::new(order))
        .with_source(Some(table.to_string()), f.db.session().engine())
}

/// Way d, SQL: the INSERTs run into a copy of the table hold the same values.
pub async fn sql(f: &Fixture<'_>, variant: &str, report: &mut Report) {
    let ty = f.ty.label;
    let copy = format!("{}.{}", f.target.schema, (f.spec.stored)(&format!("jnana_ty_c_{}", f.ty.slug())));
    let _ = f.db.run(&(f.spec.drop_table)(&copy)).await;
    if let Err(e) = f.db.run(&f.create(&copy, &format!("id int PRIMARY KEY, v {}", f.ty.sql))).await {
        report.trouble.push(format!("{ty}: the copy table: {e}"));
        return;
    }
    let Some(rs) = originals(f, Way::Sql, report).await else { return };
    let rows = result_rows(f, &rs, &copy);
    if let Some(note) = rows.not_shown(ExportFormat::SqlInsert.text_format()) {
        report.cant(ty, Way::Sql, variant, "every row", note);
    }
    let script = ExportFormat::SqlInsert.render(&rows);
    if f.db.run(&script).await.is_err() {
        // Row by row, to name the values that can't go.
        let _ = f.db.run(&format!("DELETE FROM {copy}")).await;
        for r in 0..rs.row_count() {
            let one = ExportFormat::SqlInsert.render(&rows.clone().only(&[r]));
            if let Err(e) = f.db.run(&one).await {
                let id: i64 = rs.cell(r, 0).and_then(|i| i.parse().ok()).unwrap_or(-1);
                report.cant(ty, Way::Sql, &format!("{} ({variant})", f.label(id)), e, short(&one));
            }
        }
    }
    let loaded = f.db.column(&format!("SELECT id FROM {copy}")).await.unwrap_or_default();
    for r in 0..rs.row_count() {
        let id: i64 = rs.cell(r, 0).and_then(|i| i.parse().ok()).unwrap_or(-1);
        if !loaded.contains(&id.to_string()) {
            continue;
        }
        let condition = if id == 0 {
            "v IS NULL".to_string()
        } else {
            (f.spec.same)(f.ty, "v", &f.value_of(id))
        };
        match f.db.column(&format!("SELECT CASE WHEN {condition} THEN 1 ELSE 0 END FROM {copy} WHERE id = {id}")).await {
            Ok(v) if v.first().is_some_and(|v| v == "1") => report.ok(ty, Way::Sql),
            // A rounded value loads as another one, and the export says so.
            Ok(_) if rows.not_shown(ExportFormat::SqlInsert.text_format()).is_some_and(|t| t.contains("rounded")) => {
                report.cant(ty, Way::Sql, &format!("{} ({variant})", f.label(id)), quoted(rs.cell(r, 1)), "written rounded, and said")
            }
            Ok(_) => {
                let one = ExportFormat::SqlInsert.render(&rows.clone().only(&[r]));
                report.differs(ty, Way::Sql, &format!("{} ({variant})", f.label(id)), quoted(rs.cell(r, 1)), format!("another value loaded by {}", short(&one)));
            }
            Err(e) => report.trouble.push(format!("{ty}: comparing the copy: {e}")),
        }
    }
    let _ = f.db.run(&(f.spec.drop_table)(&copy)).await;
}

/// RFC 4180 rows; an empty field without quotes is NULL.
fn parse_csv(text: &str) -> Vec<Vec<Option<String>>> {
    let mut rows = Vec::new();
    let mut row = Vec::new();
    let mut field = String::new();
    let (mut quoted, mut was_quoted) = (false, false);
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if quoted {
            match c {
                '"' if chars.peek() == Some(&'"') => {
                    chars.next();
                    field.push('"');
                }
                '"' => quoted = false,
                c => field.push(c),
            }
            continue;
        }
        match c {
            '"' => (quoted, was_quoted) = (true, true),
            ',' | '\n' => {
                row.push((was_quoted || !field.is_empty()).then(|| std::mem::take(&mut field)));
                was_quoted = false;
                if c == '\n' {
                    rows.push(std::mem::take(&mut row));
                }
            }
            '\r' if chars.peek() == Some(&'\n') => {}
            c => field.push(c),
        }
    }
    rows
}

/// `json` with every number outside a string as `0`, for reading its shape
/// without a double's limit.
fn numbers_as_zero(json: &str) -> String {
    let mut out = String::with_capacity(json.len());
    let (mut string, mut escaped, mut number) = (false, false, false);
    for c in json.chars() {
        if number && matches!(c, '0'..='9' | '.' | 'e' | 'E' | '+' | '-') {
            continue;
        }
        number = !string && matches!(c, '0'..='9' | '-');
        if number {
            out.push('0');
            continue;
        }
        if string {
            string = escaped || c != '"';
            escaped = !escaped && c == '\\';
        } else {
            string = c == '"';
        }
        out.push(c);
    }
    out
}

/// Way d, CSV and JSON.
pub async fn csv_and_json(f: &Fixture<'_>, report: &mut Report) {
    let ty = f.ty.label;
    let Some(rs) = originals(f, Way::Csv, report).await else { return };
    let rows = result_rows(f, &rs, &f.name());
    let kind = rs.columns[1].kind;

    let parsed = parse_csv(&ExportFormat::Csv.render(&rows));
    for r in 0..rs.row_count() {
        let id: i64 = rs.cell(r, 0).and_then(|i| i.parse().ok()).unwrap_or(-1);
        let got = parsed.get(r + 1).and_then(|row| row.get(1));
        match got {
            Some(got) if got.as_deref() == rs.cell(r, 1).map(jnana_db::stand_in_words) => report.ok(ty, Way::Csv),
            got => report.differs(ty, Way::Csv, f.label(id), quoted(rs.cell(r, 1)), format!("{got:?}")),
        }
    }

    let text = ExportFormat::Json.render(&rows);
    // The numbers are compared below by their digits, as text: a parser holds
    // them in a double, and refuses one too large for it.
    let parsed: Vec<serde_json::Value> = match serde_json::from_str(&numbers_as_zero(&text)) {
        Ok(p) => p,
        Err(e) => {
            report.differs(ty, Way::Json, "file", "JSON", format!("not JSON: {e}"));
            return;
        }
    };
    for r in 0..rs.row_count() {
        let id: i64 = rs.cell(r, 0).and_then(|i| i.parse().ok()).unwrap_or(-1);
        // The column's name as the server gives it.
        let v = &rs.columns[1].name;
        let got = parsed.get(r).and_then(|o| o.get(v));
        // A file holds a stand-in's words, never its mark.
        let want = rs.cell(r, 1).map(jnana_db::stand_in_words);
        let same = match (want, got) {
            (None, Some(g)) => g.is_null(),
            // A JSON column's value is that value itself, `null` and a
            // string included.
            (Some(w), Some(_)) if kind == ValueKind::Json => text.contains(&format!("\"{v}\": {w}}}")),
            (Some(w), Some(serde_json::Value::String(g))) => g == w,
            // A JSON null value can't be told from SQL NULL.
            (Some(_), Some(serde_json::Value::Null)) => false,
            (Some(w), Some(serde_json::Value::Bool(g))) if kind == ValueKind::Bool => w == g.to_string(),
            // A number goes in bare: the text itself, not a parsed number,
            // which would lose digits.
            (Some(w), Some(_)) => kind == ValueKind::Number && text.contains(&format!("\"{v}\": {w}}}")),
            (_, None) => false,
        };
        // A JSON null is written as null; the export has to say so.
        let told = want == Some("null") && rows.not_shown(ExportFormat::Json.text_format()).is_some_and(|t| t.contains("JSON null"));
        if same {
            report.ok(ty, Way::Json);
        } else if told {
            report.cant(ty, Way::Json, f.label(id), quoted(want), "written as null, and said");
        } else {
            report.differs(ty, Way::Json, f.label(id), quoted(want), got.map(|g| short(&g.to_string())).unwrap_or_else(|| "nothing".into()));
        }
    }
}
