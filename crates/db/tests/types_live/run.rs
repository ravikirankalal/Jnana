//! The order of the check: fixtures, then for each type the ways, and the
//! drop of everything made.
//!
//! Not here: each way (`read`, `write`, `out`, `query`), the catalog's part
//! (`catalog`).

use jnana_db::sql::TableRef;

use super::db::Db;
use super::env::Server;
use super::report::{Report, Way};
use super::spec::{Spec, Type, Variant};
use super::{catalog, out, query, read, write};

/// One type's table: what every way needs.
pub struct Fixture<'a> {
    pub db: &'a Db,
    pub spec: &'a Spec,
    pub ty: &'a Type,
    pub target: TableRef,
    /// The rows: id, value's label. Row 0 is NULL.
    pub rows: Vec<(i64, &'static str)>,
}

impl Fixture<'_> {
    pub fn name(&self) -> String {
        format!("{}.{}", self.target.schema, self.target.name)
    }

    pub fn label(&self, id: i64) -> &'static str {
        self.rows.iter().find(|(i, _)| *i == id).map(|(_, l)| *l).unwrap_or("?")
    }

    /// `name` as the server stores a column made unquoted, which is how
    /// Jnana's quoted names must have it: Oracle folds it to upper case.
    pub fn column(&self, name: &str) -> String {
        if self.db.session().engine() == jnana_db::Engine::Oracle { name.to_ascii_uppercase() } else { name.to_string() }
    }

    /// The server's own text of column or expression `v`.
    pub fn text(&self, v: &str) -> String {
        match self.ty.shown {
            Some(form) => form.replace("{v}", v),
            None => (self.spec.text)(v),
        }
    }

    /// The subquery for the value of row `id` of this table.
    pub fn value_of(&self, id: i64) -> String {
        format!("(SELECT v FROM {} WHERE id = {id})", self.name())
    }

    /// `CREATE TABLE name (columns)` with what the type needs after it.
    pub fn create(&self, name: &str, columns: &str) -> String {
        let bare = name.rsplit('.').next().unwrap_or(name);
        format!("CREATE TABLE {name} ({columns}) {}", self.ty.clause.replace("{t}", bare))
    }

    /// id and the server's text of `v`, in order of id.
    pub async fn snapshot(&self, table: &str) -> Result<Vec<(i64, Option<String>)>, String> {
        let rs = self.db.run(&format!("SELECT id, {} FROM {table} ORDER BY id", self.text("v"))).await?;
        Ok((0..rs.row_count())
            .map(|r| (rs.cell(r, 0).and_then(|i| i.parse().ok()).unwrap_or(-1), rs.cell(r, 1).map(str::to_string)))
            .collect())
    }
}

pub async fn all(server: &Server, spec: &Spec) -> Report {
    let mut report = Report::new(spec.expected);
    let db = Db::connect(server.profile.clone()).await;
    let version = db.session().server_info().version;
    report.notes.push(format!("server: {version}"));
    let major: u32 = db.column(spec.major_version).await.expect("version").first().and_then(|v| v.parse().ok()).expect("major version");
    let schema = db.column(spec.schema).await.expect("schema").into_iter().next().expect("a schema");

    for sql in spec.teardown {
        let _ = db.run(sql).await;
    }
    for sql in spec.setup {
        if let Err(e) = db.run(sql).await {
            report.trouble.push(format!("setup `{sql}`: {e}"));
        }
    }

    catalog::completeness(&db, spec, &mut report).await;
    for ty in spec.types {
        if major < ty.since {
            report.not_applicable(ty.label, Way::Shown);
            continue;
        }
        one_type(&db, spec, ty, &schema, &mut report).await;
    }
    catalog::offered_types(&db, spec, &schema, &version, &mut report).await;
    catalog::same_names(&db, spec, &schema, &mut report).await;

    for sql in spec.teardown {
        if let Err(e) = db.run(sql).await {
            report.trouble.push(format!("teardown `{sql}`: {e}"));
        }
    }
    db.conn.close().await;
    report
}

/// Sets the session up as `variant` does; `false`, noted, when the server
/// can't (a named time zone without its tables).
pub async fn set_up(db: &Db, variant: &Variant, report: &mut Report) -> bool {
    for sql in variant.set {
        if let Err(e) = db.run(sql).await {
            report.notes.push(format!("variant {} skipped: `{sql}`: {e}", variant.name));
            set_back(db, variant.reset).await;
            return false;
        }
    }
    true
}

pub async fn set_back(db: &Db, reset: &[&str]) {
    for sql in reset {
        let _ = db.run(sql).await;
    }
}

async fn one_type(db: &Db, spec: &Spec, ty: &Type, schema: &str, report: &mut Report) {
    let table = (spec.stored)(&format!("jnana_ty_{}", ty.slug()));
    let target = TableRef::new(schema, table);
    let mut f = Fixture { db, spec, ty, target, rows: Vec::new() };
    let name = f.name();
    let _ = db.run(&(spec.drop_table)(&name)).await;
    if let Err(e) = db.run(&f.create(&name, &format!("id int PRIMARY KEY, v {}", ty.sql))).await {
        report.trouble.push(format!("{}: CREATE TABLE: {e}", ty.label));
        return;
    }
    if let Err(e) = db.run(&format!("INSERT INTO {name} (id) VALUES (0)")).await {
        report.trouble.push(format!("{}: the NULL row: {e}", ty.label));
    }
    f.rows.push((0, "NULL"));
    for sql in spec.fixture_set {
        if let Err(e) = db.run(sql).await {
            report.trouble.push(format!("`{sql}`: {e}"));
        }
    }
    for (i, (label, expression)) in ty.values.iter().enumerate() {
        let id = i as i64 + 1;
        match db.run(&format!("INSERT INTO {name} (id, v) VALUES ({id}, {expression})")).await {
            Ok(_) => f.rows.push((id, *label)),
            Err(e) => report.trouble.push(format!("{} / {label}: the server refused the value: {e}", ty.label)),
        }
    }
    set_back(db, spec.fixture_reset).await;

    // As Jnana opens the session, then as a user may have set it up.
    let mut shown = None;
    for (i, variant) in spec.variants.iter().enumerate() {
        if !set_up(db, variant, report).await {
            continue;
        }
        let read = read::shown(&f, variant.name, report).await;
        if let Some(read) = &read {
            read::literals(&f, variant.name, read, report).await;
            if variant.sql && i > 0 {
                out::sql(&f, variant.name, report).await;
            }
        }
        set_back(db, variant.reset).await;
        if i == 0 {
            shown = read;
        }
    }
    let Some(shown) = shown else {
        let _ = db.run(&(spec.drop_table)(&name)).await;
        return;
    };

    // Reads of the originals first; the edits change the table.
    read::names(&f, &shown, report).await;
    out::sql(&f, "default", report).await;
    out::csv_and_json(&f, report).await;
    query::filters_and_sorts(&f, &shown, report).await;
    write::edits(&f, &shown, report).await;
    write::misfits(&f, "as the server is set", report).await;
    if !spec.fixture_set.is_empty() {
        // Without the server's strictness, where the engine has such a mode.
        for sql in spec.fixture_set {
            let _ = db.run(sql).await;
        }
        write::misfits(&f, "not strict", report).await;
        set_back(db, spec.fixture_reset).await;
    }
    if ty.key {
        for (i, variant) in spec.variants.iter().enumerate() {
            if i == 0 || variant.keys {
                write::keys(&f, variant, report).await;
            }
        }
    } else {
        report.not_applicable(ty.label, Way::Key);
    }
    let _ = db.run(&(spec.drop_table)(&name)).await;
}
