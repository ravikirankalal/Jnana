//! Details of one table or view for the inspector: columns, indexes,
//! constraints, the server's DDL, and size. The engine backends fill
//! [`TableDetails`]; the pure helpers here (index column lists, constraint
//! wrapping, PostgreSQL's composed `CREATE TABLE`) are unit tested.

use crate::{ColumnInfo, Engine, ObjectKind, sql::quote_ident};

/// Everything the inspector shows about one table or view.
#[derive(Debug, Clone)]
pub struct TableDetails {
    pub schema: String,
    pub name: String,
    pub kind: ObjectKind,
    pub columns: Vec<ColumnInfo>,
    pub indexes: Vec<IndexInfo>,
    /// Every constraint, the primary key included (see
    /// [`TableDetails::listed_constraints`] for the ones the inspector lists).
    pub constraints: Vec<ConstraintInfo>,
    /// The definition as the server gives it (MySQL `SHOW CREATE TABLE`,
    /// Oracle `DBMS_METADATA.GET_DDL`) or, for PostgreSQL, composed from the
    /// catalog; `Err` with the server's message when it could not be read.
    pub ddl: Result<String, String>,
    /// Planner/statistics estimate, not an exact count.
    pub row_estimate: Option<i64>,
    /// Table plus its indexes, where the engine reports it.
    pub size_bytes: Option<i64>,
}

/// A part of [`TableDetails`] that can be read on its own, as the inspector's
/// tab that shows it is opened (`Connection::table_details_part`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DetailsPart {
    /// `columns` and `row_estimate`.
    Columns,
    /// `indexes` and `size_bytes` (the table's size includes its indexes).
    Indexes,
    /// `constraints`.
    Constraints,
    /// `ddl`.
    Ddl,
}

impl DetailsPart {
    pub const ALL: [DetailsPart; 4] = [Self::Columns, Self::Indexes, Self::Constraints, Self::Ddl];

    pub fn index(self) -> usize {
        self as usize
    }
}

/// What `Connection::table_details_part` read: `details` has the fields of
/// `parts` filled, the others empty. Engines where everything comes cheaply
/// (PostgreSQL, MySQL) return every part at once.
#[derive(Debug, Clone)]
pub struct PartialDetails {
    pub details: TableDetails,
    pub parts: Vec<DetailsPart>,
}

impl TableDetails {
    /// Nothing read yet: no columns, indexes, constraints or DDL.
    pub fn empty(schema: &str, name: &str, kind: ObjectKind) -> Self {
        TableDetails {
            schema: schema.to_string(),
            name: name.to_string(),
            kind,
            columns: Vec::new(),
            indexes: Vec::new(),
            constraints: Vec::new(),
            ddl: Ok(String::new()),
            row_estimate: None,
            size_bytes: None,
        }
    }

    /// Copies the fields of `part` from `other`.
    pub fn take_part(&mut self, part: DetailsPart, other: &TableDetails) {
        match part {
            DetailsPart::Columns => {
                self.columns = other.columns.clone();
                self.row_estimate = other.row_estimate;
            }
            DetailsPart::Indexes => {
                self.indexes = other.indexes.clone();
                self.size_bytes = other.size_bytes;
            }
            DetailsPart::Constraints => self.constraints = other.constraints.clone(),
            DetailsPart::Ddl => self.ddl = other.ddl.clone(),
        }
    }

    /// Whether `column` takes part in a foreign key: from the column itself
    /// where the engine marks it (Oracle), else from the constraints.
    pub fn is_foreign_key(&self, column: &str) -> bool {
        self.columns.iter().any(|c| c.name == column && c.foreign_key)
            || self
                .constraints
                .iter()
                .any(|c| c.kind == ConstraintKind::ForeignKey && c.columns.iter().any(|k| k == column))
    }

    /// The constraints the Constraints tab lists: foreign keys, checks and
    /// unique constraints. The primary key shows as the key mark on its
    /// columns and as its index.
    pub fn listed_constraints(&self) -> impl Iterator<Item = &ConstraintInfo> {
        self.constraints.iter().filter(|c| c.kind != ConstraintKind::PrimaryKey)
    }

    /// The tables this one references, as `customers(id)`, in constraint order.
    pub fn references(&self) -> Vec<&str> {
        let mut out: Vec<&str> = Vec::new();
        for r in self.constraints.iter().filter_map(|c| c.references.as_deref()) {
            if !out.contains(&r) {
                out.push(r);
            }
        }
        out
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IndexInfo {
    pub name: String,
    /// Backs the primary key.
    pub primary: bool,
    pub unique: bool,
    /// Access method (`btree`, `hash`, `gin`; `BTREE` for MySQL; `NORMAL` for
    /// Oracle), when known.
    pub method: Option<String>,
    /// Columns or expressions in index order, with `DESC` where it applies:
    /// `"placed_at DESC"`, `"lower(email)"`.
    pub columns: String,
    pub size_bytes: Option<i64>,
}

impl IndexInfo {
    /// The pill the inspector shows: `PRIMARY`, `UNIQUE` or `INDEX`.
    pub fn kind_label(&self) -> &'static str {
        if self.primary {
            "PRIMARY"
        } else if self.unique {
            "UNIQUE"
        } else {
            "INDEX"
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConstraintKind {
    PrimaryKey,
    ForeignKey,
    Unique,
    Check,
    /// Exclusion constraints and other engine-specific kinds.
    Other,
}

impl ConstraintKind {
    pub fn label(self) -> &'static str {
        match self {
            ConstraintKind::PrimaryKey => "PRIMARY KEY",
            ConstraintKind::ForeignKey => "FOREIGN KEY",
            ConstraintKind::Unique => "UNIQUE",
            ConstraintKind::Check => "CHECK",
            ConstraintKind::Other => "CONSTRAINT",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConstraintInfo {
    pub name: String,
    pub kind: ConstraintKind,
    pub columns: Vec<String>,
    /// The definition for display, wrapped before `REFERENCES`:
    /// `"FOREIGN KEY (customer_id)\n  REFERENCES customers(id) ON DELETE RESTRICT"`.
    pub definition: String,
    /// Foreign keys: the referenced table and columns, `customers(id)`.
    pub references: Option<String>,
    /// Foreign keys: the `ON DELETE` rule (`NO ACTION`, `CASCADE`, …).
    pub on_delete: Option<String>,
}

/// A foreign key's display definition from its parts.
pub(crate) fn foreign_key_definition(columns: &[String], references: &str, on_delete: Option<&str>) -> String {
    let mut s = format!("FOREIGN KEY ({})\n  REFERENCES {references}", columns.join(", "));
    if let Some(rule) = on_delete {
        s.push_str(&format!(" ON DELETE {rule}"));
    }
    s
}

/// A server-given constraint definition (`pg_get_constraintdef`) for the
/// Constraints list: a line break before `REFERENCES`, and the `ON DELETE`
/// rule spelled out when the server left the default implicit.
pub(crate) fn display_definition(def: &str, kind: ConstraintKind, on_delete: Option<&str>) -> String {
    let mut s = def.trim().to_string();
    if kind == ConstraintKind::ForeignKey {
        if let Some(rule) = on_delete
            && !s.contains("ON DELETE")
        {
            // Right after `REFERENCES t(cols)`, before MATCH/ON UPDATE/DEFERRABLE.
            let ref_end = s.find(" REFERENCES ").and_then(|r| s[r..].find(')').map(|p| r + p + 1)).unwrap_or(s.len());
            s.insert_str(ref_end, &format!(" ON DELETE {rule}"));
        }
        if let Some(pos) = s.find(" REFERENCES ") {
            s.replace_range(pos..pos + 1, "\n  ");
        }
    }
    s
}

/// The PostgreSQL `confdeltype` code as SQL.
pub(crate) fn pg_fk_rule(code: &str) -> Option<&'static str> {
    Some(match code {
        "a" => "NO ACTION",
        "r" => "RESTRICT",
        "c" => "CASCADE",
        "n" => "SET NULL",
        "d" => "SET DEFAULT",
        _ => return None,
    })
}

/// Method and column list of a `pg_get_indexdef` result:
/// `CREATE INDEX i ON public.t USING btree (placed_at DESC) WHERE …` gives
/// `(Some("btree"), "placed_at DESC")`. Balanced parentheses, quotes kept.
pub(crate) fn pg_index_parts(indexdef: &str) -> (Option<String>, String) {
    let Some(using) = indexdef.find(" USING ") else { return (None, String::new()) };
    let rest = &indexdef[using + " USING ".len()..];
    let method_end = rest.find([' ', '(']).unwrap_or(rest.len());
    let method = rest[..method_end].to_string();
    let rest = &rest[method_end..];
    let Some(open) = rest.find('(') else { return (Some(method), String::new()) };
    (Some(method), balanced(&rest[open..]).unwrap_or_default())
}

/// The contents of the parenthesised group `s` starts with, or `None` when it
/// does not close.
fn balanced(s: &str) -> Option<String> {
    let mut depth = 0usize;
    let mut quote: Option<char> = None;
    for (i, c) in s.char_indices() {
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (Some(_), _) => {}
            (None, '\'' | '"') => quote = Some(c),
            (None, '(') => depth += 1,
            (None, ')') => {
                depth -= 1;
                if depth == 0 {
                    return Some(s[1..i].to_string());
                }
            }
            _ => {}
        }
    }
    None
}

/// A `pg_get_indexdef` statement laid out like the rest of the composed DDL:
/// the table on its own line, `USING btree` (the default) dropped.
pub(crate) fn pg_index_statement(indexdef: &str) -> String {
    let s = indexdef.trim().replacen(" USING btree ", " ", 1);
    let s = match s.find(" ON ") {
        Some(pos) => format!("{}\n  ON {}", &s[..pos], &s[pos + 4..]),
        None => s,
    };
    format!("{s};")
}

/// One column of a PostgreSQL table, as `CREATE TABLE` needs it.
#[derive(Debug, Clone, Default)]
pub(crate) struct PgColumnDef {
    pub name: String,
    /// `format_type` output.
    pub data_type: String,
    pub not_null: bool,
    pub default: Option<String>,
    /// `attidentity`: `a` (ALWAYS) or `d` (BY DEFAULT).
    pub identity: Option<char>,
    /// `attgenerated`: `s` (STORED) or `v` (VIRTUAL, PostgreSQL 18);
    /// `default` is then the generation expression.
    pub generated: Option<char>,
}

/// PostgreSQL has no single function for a table's DDL; this composes it the
/// way `pg_dump` lays it out: columns, then the constraints by name (from
/// `pg_get_constraintdef`), then the indexes that no constraint owns (from
/// `pg_get_indexdef`). `qualified` is the quoted `schema.table`.
pub(crate) fn compose_pg_create_table(
    qualified: &str,
    columns: &[PgColumnDef],
    constraints: &[(String, String)],
    indexes: &[String],
    partition_by: Option<&str>,
) -> String {
    let mut lines: Vec<String> = Vec::new();
    for c in columns {
        let mut line = format!("  {} {}", quote_ident(&c.name, Engine::Postgres), c.data_type);
        if let Some(kind) = c.generated {
            if let Some(expr) = &c.default {
                let how = if kind == 'v' { "VIRTUAL" } else { "STORED" };
                line.push_str(&format!("\n    GENERATED ALWAYS AS ({expr}) {how}"));
            }
        } else if let Some(kind) = c.identity {
            let how = if kind == 'a' { "ALWAYS" } else { "BY DEFAULT" };
            line.push_str(&format!("\n    GENERATED {how} AS IDENTITY"));
        } else if let Some(default) = &c.default {
            line.push_str(&format!(" DEFAULT {default}"));
        }
        if c.not_null {
            line.push_str(" NOT NULL");
        }
        lines.push(line);
    }
    for (name, def) in constraints {
        let mut def = def.trim().to_string();
        if def.starts_with("FOREIGN KEY") {
            for needle in [" REFERENCES ", " ON DELETE ", " ON UPDATE "] {
                if let Some(pos) = def.find(needle) {
                    def.replace_range(pos..pos + 1, "\n    ");
                }
            }
        }
        lines.push(format!("  CONSTRAINT {}\n    {def}", quote_ident(name, Engine::Postgres)));
    }
    let mut out = format!("CREATE TABLE {qualified} (\n{}\n)", lines.join(",\n"));
    if let Some(p) = partition_by {
        out.push_str(&format!("\nPARTITION BY {p}"));
    }
    out.push(';');
    for ix in indexes {
        out.push_str("\n\n");
        out.push_str(&pg_index_statement(ix));
    }
    out
}

/// A view's DDL from `pg_get_viewdef`.
pub(crate) fn compose_pg_view(qualified: &str, materialized: bool, body: &str) -> String {
    let kind = if materialized { "MATERIALIZED VIEW" } else { "VIEW" };
    let body = body.trim().trim_end_matches(';');
    format!("CREATE {kind} {qualified} AS\n{body};")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn index_parts_from_indexdef() {
        assert_eq!(
            pg_index_parts("CREATE UNIQUE INDEX orders_pkey ON public.orders USING btree (id)"),
            (Some("btree".into()), "id".into())
        );
        assert_eq!(
            pg_index_parts("CREATE INDEX i ON public.orders USING btree (placed_at DESC) WHERE (status = 'a)b'::text)"),
            (Some("btree".into()), "placed_at DESC".into())
        );
        assert_eq!(
            pg_index_parts("CREATE INDEX i ON s.t USING gin (lower((name)::text), \"Odd)\") INCLUDE (x)"),
            (Some("gin".into()), "lower((name)::text), \"Odd)\"".into())
        );
        assert_eq!(pg_index_parts("nonsense"), (None, String::new()));
    }

    #[test]
    fn index_statement_layout() {
        assert_eq!(
            pg_index_statement("CREATE INDEX orders_customer_idx ON public.orders USING btree (customer_id)"),
            "CREATE INDEX orders_customer_idx\n  ON public.orders (customer_id);"
        );
        assert_eq!(
            pg_index_statement("CREATE INDEX g ON public.docs USING gin (body)"),
            "CREATE INDEX g\n  ON public.docs USING gin (body);"
        );
    }

    #[test]
    fn constraint_display() {
        assert_eq!(
            display_definition("FOREIGN KEY (customer_id) REFERENCES customers(id)", ConstraintKind::ForeignKey, Some("NO ACTION")),
            "FOREIGN KEY (customer_id)\n  REFERENCES customers(id) ON DELETE NO ACTION"
        );
        assert_eq!(
            display_definition(
                "FOREIGN KEY (a) REFERENCES t(id) ON DELETE CASCADE",
                ConstraintKind::ForeignKey,
                Some("CASCADE")
            ),
            "FOREIGN KEY (a)\n  REFERENCES t(id) ON DELETE CASCADE"
        );
        assert_eq!(
            display_definition("FOREIGN KEY (a) REFERENCES t(id) ON UPDATE CASCADE", ConstraintKind::ForeignKey, Some("NO ACTION")),
            "FOREIGN KEY (a)\n  REFERENCES t(id) ON DELETE NO ACTION ON UPDATE CASCADE"
        );
        assert_eq!(display_definition("CHECK ((total >= 0))", ConstraintKind::Check, None), "CHECK ((total >= 0))");
        assert_eq!(
            foreign_key_definition(&["customer_id".into()], "customers(id)", Some("RESTRICT")),
            "FOREIGN KEY (customer_id)\n  REFERENCES customers(id) ON DELETE RESTRICT"
        );
        assert_eq!(pg_fk_rule("r"), Some("RESTRICT"));
        assert_eq!(pg_fk_rule("?"), None);
    }

    #[test]
    fn composes_create_table_like_the_mockup() {
        let col = |name: &str, ty: &str, not_null: bool, default: Option<&str>| PgColumnDef {
            name: name.into(),
            data_type: ty.into(),
            not_null,
            default: default.map(str::to_string),
            ..Default::default()
        };
        let columns = vec![
            col("id", "bigint", true, None),
            col("placed_at", "timestamp with time zone", true, Some("now()")),
            col("ref", "uuid", false, None),
            PgColumnDef { identity: Some('a'), ..col("n", "integer", true, None) },
            PgColumnDef { generated: Some('s'), ..col("Total2", "numeric", false, Some("(total * 2)")) },
            PgColumnDef { generated: Some('v'), ..col("Total3", "numeric", false, Some("(total * 3)")) },
        ];
        let constraints = vec![
            ("orders_pkey".to_string(), "PRIMARY KEY (id)".to_string()),
            (
                "orders_customer_id_fkey".to_string(),
                "FOREIGN KEY (customer_id) REFERENCES public.customers(id) ON DELETE RESTRICT".to_string(),
            ),
        ];
        let indexes = vec!["CREATE INDEX orders_placed_at_idx ON public.orders USING btree (placed_at DESC)".to_string()];
        let ddl = compose_pg_create_table("public.orders", &columns, &constraints, &indexes, None);
        assert_eq!(
            ddl,
            "CREATE TABLE public.orders (
  id bigint NOT NULL,
  placed_at timestamp with time zone DEFAULT now() NOT NULL,
  ref uuid,
  n integer
    GENERATED ALWAYS AS IDENTITY NOT NULL,
  \"Total2\" numeric
    GENERATED ALWAYS AS ((total * 2)) STORED,
  \"Total3\" numeric
    GENERATED ALWAYS AS ((total * 3)) VIRTUAL,
  CONSTRAINT orders_pkey
    PRIMARY KEY (id),
  CONSTRAINT orders_customer_id_fkey
    FOREIGN KEY (customer_id)
    REFERENCES public.customers(id)
    ON DELETE RESTRICT
);

CREATE INDEX orders_placed_at_idx
  ON public.orders (placed_at DESC);"
        );
        let partitioned = compose_pg_create_table("p", &columns[..1], &[], &[], Some("RANGE (id)"));
        assert_eq!(partitioned, "CREATE TABLE p (\n  id bigint NOT NULL\n)\nPARTITION BY RANGE (id);");
        assert_eq!(compose_pg_view("public.v", false, " SELECT 1;"), "CREATE VIEW public.v AS\nSELECT 1;");
    }

    #[test]
    fn details_helpers() {
        let fk = ConstraintInfo {
            name: "fk".into(),
            kind: ConstraintKind::ForeignKey,
            columns: vec!["customer_id".into()],
            definition: String::new(),
            references: Some("customers(id)".into()),
            on_delete: Some("NO ACTION".into()),
        };
        let pk = ConstraintInfo { kind: ConstraintKind::PrimaryKey, columns: vec!["id".into()], references: None, ..fk.clone() };
        let d = TableDetails {
            schema: "public".into(),
            name: "orders".into(),
            kind: ObjectKind::Table,
            columns: vec![],
            indexes: vec![],
            constraints: vec![pk, fk.clone(), fk],
            ddl: Ok(String::new()),
            row_estimate: None,
            size_bytes: None,
        };
        assert!(d.is_foreign_key("customer_id") && !d.is_foreign_key("id"));
        assert_eq!(d.listed_constraints().count(), 2);
        assert_eq!(d.references(), ["customers(id)"]);
    }

    #[test]
    fn parts_copy_only_their_fields() {
        let column = |name: &str, foreign_key: bool| ColumnInfo {
            name: name.into(),
            data_type: "NUMBER".into(),
            nullable: false,
            primary_key: false,
            foreign_key,
            default: None,
        };
        let mut full = TableDetails::empty("S", "T", ObjectKind::Table);
        full.columns = vec![column("ID", false), column("JOB_ID", true)];
        full.row_estimate = Some(7);
        full.size_bytes = Some(65536);
        full.ddl = Ok("CREATE TABLE T".into());

        let mut shown = TableDetails::empty("S", "T", ObjectKind::Table);
        shown.take_part(DetailsPart::Columns, &full);
        assert_eq!((shown.columns.len(), shown.row_estimate), (2, Some(7)));
        assert_eq!((shown.size_bytes, shown.ddl.clone()), (None, Ok(String::new())), "other parts stay empty");
        // The column's own mark, before any constraint is read.
        assert!(shown.is_foreign_key("JOB_ID") && !shown.is_foreign_key("ID"));
        shown.take_part(DetailsPart::Indexes, &full);
        shown.take_part(DetailsPart::Ddl, &full);
        assert_eq!((shown.size_bytes, shown.ddl), (Some(65536), Ok("CREATE TABLE T".into())));
    }
}
