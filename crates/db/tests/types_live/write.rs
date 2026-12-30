//! Writing a value as the grid does: the plan of an edit, its transaction,
//! its undo, and a row found again by a key of the type.
//!
//! Not here: reading (`read`), the export's INSERTs (`out`).

use jnana_db::sql::{EditColumn, RowChange, TableRef, edit_plan};
use jnana_db::{AppliedEdits, Column, MetaRequest, is_stand_in};

use super::report::{Report, Way, short, shown as quoted};
use super::read::Shown;
use super::run::{Fixture, set_back, set_up};
use super::spec::Variant;

/// Updated rows are `UPDATED + id`, inserted ones `INSERTED + id`.
const UPDATED: i64 = 1000;
const INSERTED: i64 = 2000;

/// The columns of `table` as the table tab hands them to the plan: the
/// result's names and types, and the catalog's type to bind as.
async fn edit_columns(f: &Fixture<'_>, table: &TableRef, result: &[Column]) -> Result<Vec<EditColumn>, String> {
    let catalog = f.db.conn.list_columns(&table.schema, &table.name, MetaRequest::soon()).await.map_err(|e| e.to_string())?;
    Ok(result
        .iter()
        .map(|c| {
            let bind_type = catalog.iter().find(|k| k.name == c.name).and_then(|k| k.bind_type.clone());
            EditColumn::new(c.name.clone(), c.type_name.clone(), bind_type)
        })
        .collect())
}

enum Keep {
    Commit,
    Undo,
}

/// One action of the grid in a transaction of its own, then committed, or
/// undone and committed.
async fn apply(f: &Fixture<'_>, table: &TableRef, columns: &[EditColumn], keys: &[usize], changes: &[RowChange], keep: Keep) -> Result<AppliedEdits, String> {
    let session = f.db.session();
    let plan = edit_plan(session.engine(), table, columns, keys, changes).map_err(|e| e.message())?;
    let txn = session.begin_edits(None).await.map_err(|e| e.error)?;
    let applied = session.run_edits(txn, &plan, Some(1), None).await.map_err(|e| e.error.lines().next().unwrap_or_default().to_string())?;
    if let Keep::Undo = keep {
        session.undo_to(txn, 1, "the data type check", None).await.map_err(|e| format!("undo: {}", e.error))?;
    }
    session.commit_edits(txn, None).await.map_err(|e| e.error)?;
    Ok(applied)
}

/// The read back of the change at `change` shows the value that was written.
fn read_back(report: &mut Report, ty: &str, value: &str, applied: &AppliedEdits, change: usize, wanted: Option<&str>) {
    let Some(saved) = applied.saved.iter().find(|s| s.change == change) else { return };
    match saved.cells.as_ref().and_then(|c| c.get(1)) {
        Some(cell) if cell.as_deref() == wanted => report.ok(ty, Way::Edit),
        Some(cell) => report.differs(ty, Way::Edit, value, quoted(wanted), format!("read back as {}", quoted(cell.as_deref()))),
        None => report.differs(ty, Way::Edit, value, quoted(wanted), "the saved row was not read back"),
    }
}

/// Ways c and its undo: each shown value written into another row, and into a
/// new one.
pub async fn edits(f: &Fixture<'_>, read: &Shown, report: &mut Report) {
    let ty = f.ty.label;
    let name = f.name();
    let ids: Vec<i64> = read.values.iter().map(|(id, _)| *id).filter(|id| !read.value(*id).is_some_and(is_stand_in)).collect();
    for id in read.values.iter().map(|(id, _)| *id).filter(|id| !ids.contains(id)) {
        report.cant(ty, Way::Edit, f.label(id), "a value", "not shown, so it can't be written");
    }
    // The NULL goes over a value, so that writing it changes something.
    let filled = f.rows.iter().map(|r| r.0).find(|id| *id > 0).unwrap_or(0);
    for &id in &ids {
        let from = if id == 0 { filled } else { 0 };
        let sql = format!("INSERT INTO {name} (id, v) SELECT {}, v FROM {name} WHERE id = {from}", UPDATED + id);
        // Where a value can't be copied by SELECT (a LOB's kind), a NULL row.
        if f.db.run(&sql).await.is_err()
            && let Err(e) = f.db.run(&format!("INSERT INTO {name} (id) VALUES ({})", UPDATED + id)).await
        {
            report.trouble.push(format!("{ty}: the row to edit: {e}"));
        }
    }
    let columns = vec![Column::new(f.column("id"), "int4"), read.column.clone()];
    let columns = match edit_columns(f, &f.target, &columns).await {
        Ok(c) => c,
        Err(e) => {
            report.trouble.push(format!("{ty}: columns: {e}"));
            return;
        }
    };
    let update = |id: i64, v: Option<&str>| RowChange::Update {
        key: vec![Some((UPDATED + id).to_string())],
        values: vec![(1, v.map(str::to_string))],
    };
    let insert = |id: i64| RowChange::Insert {
        values: vec![(0, Some((INSERTED + id).to_string())), (1, read.value(id).map(str::to_string))],
    };

    // Undo first, on rows still as they were made.
    let before = f.snapshot(&name).await;
    let undone: Vec<RowChange> = ids.iter().map(|&id| update(id, read.value(id))).collect();
    match apply(f, &f.target, &columns, &[0], &undone, Keep::Undo).await {
        Ok(_) => match (&before, f.snapshot(&name).await) {
            (Ok(before), Ok(after)) if *before == after => report.ok(ty, Way::Undo),
            (Ok(before), Ok(after)) => {
                let changed: Vec<i64> = after.iter().filter(|r| !before.contains(r)).map(|r| r.0).collect();
                report.differs(ty, Way::Undo, "all", "the table as before", format!("rows {changed:?} differ after Undo"));
            }
            _ => report.trouble.push(format!("{ty}: the table could not be read around Undo")),
        },
        // Each value's own failure is told below.
        Err(e) => report.cant(ty, Way::Undo, "all", "an update", e),
    }

    // Every value in one action; one by one if any of them fails it.
    let mut changes: Vec<(i64, bool, RowChange)> = Vec::new();
    for &id in &ids {
        changes.push((id, false, update(id, read.value(id))));
        changes.push((id, true, insert(id)));
    }
    let all: Vec<RowChange> = changes.iter().map(|c| c.2.clone()).collect();
    let mut written: Vec<(i64, i64)> = Vec::new();
    match apply(f, &f.target, &columns, &[0], &all, Keep::Commit).await {
        Ok(applied) => {
            for (i, (id, new, _)) in changes.iter().enumerate() {
                let value = format!("{} {}", f.label(*id), if *new { "(insert)" } else { "(update)" });
                read_back(report, ty, &value, &applied, i, read.value(*id));
                written.push((*id, if *new { INSERTED } else { UPDATED } + id));
            }
        }
        Err(_) => {
            for (id, new, change) in &changes {
                let value = format!("{} {}", f.label(*id), if *new { "(insert)" } else { "(update)" });
                match apply(f, &f.target, &columns, &[0], std::slice::from_ref(change), Keep::Commit).await {
                    Ok(applied) => {
                        read_back(report, ty, &value, &applied, 0, read.value(*id));
                        written.push((*id, if *new { INSERTED } else { UPDATED } + id));
                    }
                    Err(e) => report.cant(ty, Way::Edit, &value, quoted(read.value(*id)), e),
                }
            }
        }
    }

    // What the server holds now, asked by the server.
    for (id, at) in written {
        let condition = if id == 0 { "v IS NULL".to_string() } else { (f.spec.same)(f.ty, "v", &f.value_of(id)) };
        let value = format!("{} into row {at}", f.label(id));
        match f.db.column(&format!("SELECT CASE WHEN {condition} THEN 1 ELSE 0 END FROM {name} WHERE id = {at}")).await {
            Ok(v) if v.first().is_some_and(|v| v == "1") => report.ok(ty, Way::Edit),
            Ok(v) => report.differs(ty, Way::Edit, &value, quoted(read.value(id)), if v.is_empty() { "no row" } else { "another value written" }),
            Err(e) => report.trouble.push(format!("{ty}: comparing row {at}: {e}")),
        }
    }
    // Exactly those rows: the originals are as they were.
    if let (Ok(before), Ok(after)) = (before, f.snapshot(&name).await) {
        let originals = |rows: &[(i64, Option<String>)]| rows.iter().filter(|r| r.0 < UPDATED).cloned().collect::<Vec<_>>();
        if originals(&before) != originals(&after) {
            report.differs(ty, Way::Edit, "other rows", "unchanged", "a row that was not edited changed");
        }
    }
}

/// Texts the column can't hold as typed, written into a new row: a refusal is
/// right; what the server stored instead without one is noted.
pub async fn misfits(f: &Fixture<'_>, mode: &str, report: &mut Report) {
    let ty = f.ty.label;
    let name = f.name();
    let columns = vec![Column::new(f.column("id"), "int4"), Column::new(f.column("v"), "")];
    for (i, (_, typed)) in f.spec.misfits.iter().filter(|(label, _)| *label == ty).enumerate() {
        let id = 3000 + i as i64;
        let _ = f.db.run(&format!("DELETE FROM {name} WHERE id = {id}")).await;
        if let Err(e) = f.db.run(&format!("INSERT INTO {name} (id) VALUES ({id})")).await {
            report.trouble.push(format!("{ty}: the row to edit: {e}"));
            continue;
        }
        // The column's type as the grid has it.
        let result = f.db.run(&format!("SELECT v FROM {name} WHERE id = {id}")).await;
        let mut columns = columns.clone();
        if let Ok(rs) = &result {
            columns[1] = rs.columns[0].clone();
        }
        let columns = match edit_columns(f, &f.target, &columns).await {
            Ok(c) => c,
            Err(e) => {
                report.trouble.push(format!("{ty}: columns: {e}"));
                return;
            }
        };
        let change = RowChange::Update { key: vec![Some(id.to_string())], values: vec![(1, Some(typed.to_string()))] };
        match apply(f, &f.target, &columns, &[0], &[change], Keep::Commit).await {
            Ok(applied) => {
                let stored = applied.saved.first().and_then(|s| s.cells.as_ref()).and_then(|c| c.get(1)).and_then(|c| c.as_deref());
                if stored != Some(*typed) {
                    report.notes.push(format!("written ({mode}): {ty}: typed {}, stored {}", quoted(Some(typed)), quoted(stored)));
                }
                report.ok(ty, Way::Edit);
            }
            Err(e) => report.notes.push(format!("refused ({mode}): {ty}: typed {}: {e}", quoted(Some(typed)))),
        }
        let _ = f.db.run(&format!("DELETE FROM {name} WHERE id = {id}")).await;
    }
}

/// Way c, keys: rows of a table keyed by the type, updated and deleted by the
/// key as shown, in a session set up as `variant` does.
pub async fn keys(f: &Fixture<'_>, variant: &Variant, report: &mut Report) {
    let ty = f.ty.label;
    let table = TableRef::new(f.target.schema.clone(), (f.spec.stored)(&format!("jnana_ty_k_{}", f.ty.slug())));
    let name = format!("{}.{}", table.schema, table.name);
    let _ = f.db.run(&(f.spec.drop_table)(&name)).await;
    if let Err(e) = f.db.run(&f.create(&name, &format!("k {} PRIMARY KEY, n int, id int", f.ty.sql))).await {
        report.notes.push(format!("{ty}: can't be a primary key here: {e}"));
        report.not_applicable(ty, Way::Key);
        return;
    }
    for sql in f.spec.fixture_set {
        let _ = f.db.run(sql).await;
    }
    for (i, (label, expression)) in f.ty.values.iter().enumerate() {
        if label.starts_with("huge") {
            continue;
        }
        let id = i as i64 + 1;
        // Values equal to one another can't both be keys: left out.
        let _ = f.db.run(&format!("INSERT INTO {name} (k, n, id) VALUES ({expression}, 0, {id})")).await;
    }
    set_back(f.db, f.spec.fixture_reset).await;
    if set_up(f.db, variant, report).await {
        by_key(f, &table, variant.name, report).await;
        set_back(f.db, variant.reset).await;
    }
    let _ = f.db.run(&(f.spec.drop_table)(&name)).await;
}

/// Every row of the keyed table, changed by its key as this session shows it.
async fn by_key(f: &Fixture<'_>, table: &TableRef, variant: &str, report: &mut Report) {
    let ty = f.ty.label;
    let name = format!("{}.{}", table.schema, table.name);
    let read = match f.db.run(&format!("SELECT k, n, id FROM {name} ORDER BY id")).await {
        Ok(rs) => rs,
        Err(e) => {
            report.cant(ty, Way::Key, variant, "rows", e);
            return;
        }
    };
    let columns = match edit_columns(f, table, &read.columns).await {
        Ok(c) => c,
        Err(e) => {
            report.trouble.push(format!("{ty}: key columns: {e}"));
            return;
        }
    };
    let mut found = Vec::new();
    for r in 0..read.row_count() {
        let id: i64 = read.cell(r, 2).and_then(|i| i.parse().ok()).unwrap_or(-1);
        let Some(key) = read.cell(r, 0) else { continue };
        let value = &format!("{} ({variant})", f.label(id));
        let change = RowChange::Update { key: vec![Some(key.to_string())], values: vec![(1, Some((100 + id).to_string()))] };
        match apply(f, table, &columns, &[0], &[change], Keep::Commit).await {
            Ok(applied) => {
                // The server's own word for which row has the new number.
                let at = f.db.column(&format!("SELECT id FROM {name} WHERE n = {}", 100 + id)).await.unwrap_or_default();
                if at != [id.to_string()] {
                    report.differs(ty, Way::Key, value, format!("row {id} updated"), format!("rows {at:?} updated by key {}", short(key)));
                } else if applied.saved.iter().any(|s| s.cells.is_none()) {
                    report.differs(ty, Way::Key, value, "the saved row", format!("not read back by key {}", short(key)));
                } else {
                    report.ok(ty, Way::Key);
                    found.push(key.to_string());
                }
            }
            Err(e) => report.cant(ty, Way::Key, value, format!("a row with key {}", short(key)), e),
        }
    }
    // Several rows go in one DELETE by their keys; undone, so all come back.
    if found.len() > 1 {
        let deletes: Vec<RowChange> = found.iter().map(|k| RowChange::Delete { key: vec![Some(k.clone())] }).collect();
        match apply(f, table, &columns, &[0], &deletes, Keep::Undo).await {
            Ok(_) => report.ok(ty, Way::Key),
            Err(e) => report.cant(ty, Way::Key, "delete several", format!("{} rows deleted ({variant})", found.len()), e),
        }
    }
}
