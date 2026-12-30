//! What is checked once: that every built-in type has a row, that the types
//! Edit schema offers exist and read back as offered, and the names engines
//! share.
//!
//! Not here: the ways of a type's values (`run`).

use jnana_db::MetaRequest;
use jnana_db::alter::Offer;

use super::db::Db;
use super::report::{Report, Way, shown as quoted};
use super::spec::Spec;

/// The server's built-in types against the table.
pub async fn completeness(db: &Db, spec: &Spec, report: &mut Report) {
    let names: Result<Vec<String>, String> = match spec.catalog_types {
        "" => Ok(spec.documented.iter().map(|n| n.to_string()).collect()),
        query => db.column(query).await,
    };
    match names {
        Ok(names) => {
            report.notes.push(format!("{} built-in types to cover", names.len()));
            for name in names {
                let covered = spec.types.iter().any(|t| t.server_name.eq_ignore_ascii_case(&name));
                let excluded = spec.excluded.iter().find(|(n, _)| n.eq_ignore_ascii_case(&name));
                match excluded {
                    Some((_, why)) => report.notes.push(format!("no row for {name}: {why}")),
                    None if !covered => report.uncovered.push(name),
                    None => {}
                }
            }
        }
        Err(e) => report.trouble.push(format!("the catalog's types: {e}")),
    }
}

/// Every type the type list offers, created as written and named back.
pub async fn offered_types(db: &Db, spec: &Spec, schema: &str, version: &str, report: &mut Report) {
    let engine = db.session().engine();
    let table = (spec.stored)("jnana_ty_offer");
    let name = format!("{schema}.{table}");
    for choice in Offer::of(engine, version).types {
        let forms = if choice.usual.is_empty() { vec![choice.name] } else { choice.usual.to_vec() };
        for form in forms {
            let row = format!("offered: {form}");
            let _ = db.run(&(spec.drop_table)(&name)).await;
            if let Err(e) = db.run(&format!("CREATE TABLE {name} (v {form})")).await {
                report.differs(&row, Way::Name, form, "refuses it", format!("offers it: {e}"));
                continue;
            }
            let server = db.run(&(spec.column_type)(schema, &table, "v")).await.ok().and_then(|r| r.cell(0, 0).map(str::to_string));
            let details = db.conn.list_columns(schema, &table, MetaRequest::now(None).fresh()).await;
            let jnana = details.ok().and_then(|c| c.first().map(|c| c.data_type.clone()));
            let as_offered = server.as_deref().is_some_and(|s| (spec.offered_is)(s, form));
            if as_offered && server.as_deref().zip(jnana.as_deref()).is_some_and(|(s, j)| (spec.name_is)(s, j)) {
                report.ok(&row, Way::Name);
            } else {
                report.differs(&row, Way::Name, form, quoted(server.as_deref()), format!("offered {form}, shows {}", quoted(jnana.as_deref())));
            }
        }
    }
    let _ = db.run(&(spec.drop_table)(&name)).await;
}

/// One value of each shared name, against what this engine is known to show.
pub async fn same_names(db: &Db, spec: &Spec, schema: &str, report: &mut Report) {
    for sql in spec.same_name_setup {
        let _ = db.run(sql).await;
    }
    let name = format!("{schema}.{}", (spec.stored)("jnana_ty_same"));
    for case in spec.same_names {
        let row = format!("same name: {}", case.name);
        let _ = db.run(&(spec.drop_table)(&name)).await;
        let mut made = db.run(&format!("CREATE TABLE {name} (v {})", case.sql)).await;
        if made.is_ok() {
            made = db.run(&format!("INSERT INTO {name} (v) VALUES ({})", case.input)).await;
        }
        if made.is_ok() {
            made = db.run(&format!("SELECT v FROM {name}")).await;
        }
        match made {
            Ok(rs) if rs.row_count() == 1 && rs.cell(0, 0) == case.shown => report.ok(&row, Way::Shown),
            Ok(rs) => report.differs(&row, Way::Shown, case.note, quoted(case.shown), quoted(rs.cell(0, 0))),
            Err(e) => report.differs(&row, Way::Shown, case.note, quoted(case.shown), e),
        }
    }
    let _ = db.run(&(spec.drop_table)(&name)).await;
}
