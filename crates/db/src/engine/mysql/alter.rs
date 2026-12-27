//! MySQL's and MariaDB's statements for a schema change. A column is always
//! restated in full (a `MODIFY` or `CHANGE` drops what it doesn't say).
//!
//! The plan runs under strict `sql_mode`: without it the server writes `''`
//! over NULLs and cuts longer text with a warning instead of refusing.
//!
//! Not here: what changed (`alter::diff`), reading the table (`table`).

use crate::alter::diff::{ColumnDiff, Diff, KeyDiff, Script, step, text_length};
use crate::alter::{AlterStep, Change, DraftLine, Effect, Identity, KeyKind, KeyRole, SchemaColumn};

pub(crate) fn script(d: &Diff) -> Script {
    let steps = if d.draft.is_new_table() { create(d) } else { change(d) };
    Script {
        // Both old values first: once that ran, there is something to put back.
        before: vec![
            "SET @jnana_lock_wait = @@SESSION.lock_wait_timeout, @jnana_sql_mode = @@SESSION.sql_mode".into(),
            "SET SESSION lock_wait_timeout = 10".into(),
            "SET SESSION sql_mode = CONCAT_WS(',', NULLIF(@@SESSION.sql_mode, ''), 'STRICT_ALL_TABLES')".into(),
        ],
        steps,
        after: vec![
            "SET SESSION sql_mode = @jnana_sql_mode".into(),
            "SET SESSION lock_wait_timeout = @jnana_lock_wait".into(),
        ],
    }
}

/// Whether a copying `ALTER` makes writes wait: MySQL and MariaDB before 11
/// do, MariaDB from 11.4 doesn't; in between it isn't known.
fn writes_wait(d: &Diff) -> Option<bool> {
    let mut numbers = d.draft.base().version.split(|c: char| !c.is_ascii_digit()).filter_map(|n| n.parse::<u32>().ok());
    let version = (numbers.next().unwrap_or(0), numbers.next().unwrap_or(0));
    if !mariadb(d) || version < (11, 0) {
        Some(true)
    } else if version >= (11, 4) {
        Some(false)
    } else {
        None
    }
}

fn copy_effects(d: &Diff, copies: bool) -> Vec<Effect> {
    match writes_wait(d) {
        Some(writes_wait) if copies => d.costs([Effect::CopiesTable { size_bytes: d.size(), writes_wait }]),
        _ => Vec::new(),
    }
}

/// The bytes a character of this column can take, where it is known.
fn char_bytes(d: &Diff, c: &SchemaColumn) -> Option<u32> {
    let from_collation = c.collation.as_deref().and_then(|name| {
        [("utf8mb4", 4), ("utf8mb3", 3), ("utf8_", 3), ("latin1", 1), ("ascii", 1)]
            .iter()
            .find(|(set, _)| name.starts_with(set))
            .map(|(_, bytes)| *bytes)
    });
    from_collation.or_else(|| d.draft.base().limits.char_bytes.map(u32::from))
}

/// MariaDB makes an index that isn't unique on the beginning of a value too
/// long for a key, with only a warning.
fn prefix(d: &Diff, k: &KeyDiff) -> Option<Effect> {
    let limit = d.draft.base().limits.index_key_bytes?;
    if !matches!(k.kind, KeyKind::Index { unique: false, .. }) {
        return None;
    }
    let [(column, _)] = k.columns.as_slice() else { return None };
    let c = d.draft.columns().iter().find(|c| !c.dropped && c.value.name == *column)?;
    let t = c.value.type_sql.to_ascii_lowercase();
    // TEXT and BLOB columns take no whole key either; the tiny ones fit.
    let long = |kind: &str| ["", "medium", "long"].iter().any(|size| t.starts_with(&format!("{size}{kind}")));
    let (length, width) = if t.starts_with("varbinary") || t.starts_with("binary") {
        (t.split_once('(')?.1.split(')').next()?.parse().ok()?, 1)
    } else if long("blob") {
        (65_535, 1)
    } else if long("text") {
        (65_535, char_bytes(d, &c.value)?)
    } else {
        (text_length(&t)?, char_bytes(d, &c.value)?)
    };
    (length * width > limit).then(|| Effect::IndexesPrefix { column: column.clone(), chars: limit / width })
}

/// Whether the change of type makes the server copy the table, as measured on
/// MariaDB and as MySQL's documentation states.
fn copies(d: &Diff, c: &ColumnDiff) -> bool {
    let Some(was) = c.was else { return false };
    let (old, new) = (was.type_sql.to_ascii_lowercase(), c.now.type_sql.to_ascii_lowercase());
    if old == new || new.starts_with("enum") || new.starts_with("set(") {
        return false;
    }
    if old.starts_with("varchar") && new.starts_with("varchar") {
        let Some((a, b)) = text_length(&old).zip(text_length(&new)) else { return false };
        // A length up to 255 bytes is written in one byte, a longer one in two.
        return b < a
            || match char_bytes(d, was) {
                Some(width) => a * width <= 255 && b * width > 255,
                None => a <= 63 && b > 255,
            };
    }
    if !mariadb(d) {
        return true;
    }
    let whole = |t: &str| ["tinyint", "smallint", "mediumint", "int", "bigint"].into_iter().find(|w| t.starts_with(w));
    let whole_changed = whole(&old).zip(whole(&new)).is_some_and(|(a, b)| a != b);
    whole_changed || (old.starts_with("decimal") && new.starts_with("decimal"))
}

fn mariadb(d: &Diff) -> bool {
    d.draft.base().version.to_ascii_lowercase().contains("mariadb")
}

/// `RENAME COLUMN` came with MySQL 8.0 and MariaDB 10.5.2.
fn has_rename_column(version: &str) -> bool {
    let mut numbers = version.split(|c: char| !c.is_ascii_digit()).filter_map(|n| n.parse::<u32>().ok());
    let version = (numbers.next().unwrap_or(0), numbers.next().unwrap_or(0));
    if mariadb_text(version.0) { version >= (10, 5) } else { version >= (8, 0) }
}

fn mariadb_text(major: u32) -> bool {
    major >= 10
}

/// Whether a column of this type takes a collation.
fn textual(type_sql: &str) -> bool {
    let t = type_sql.to_ascii_lowercase();
    ["char", "text", "enum", "set("].iter().any(|k| t.contains(k)) && !t.contains("binary")
}

fn definition(d: &Diff, c: &SchemaColumn) -> String {
    let mut s = format!("{} {}", d.ident(&c.name), c.type_sql);
    if let Some(collation) = c.collation.as_ref().filter(|_| textual(&c.type_sql)) {
        s.push_str(&format!(" COLLATE {collation}"));
    }
    // Said either way: a TIMESTAMP without it is not null on older servers.
    s.push_str(if c.nullable { " NULL" } else { " NOT NULL" });
    if let Some(default) = &c.default {
        s.push_str(&format!(" DEFAULT {default}"));
    }
    if c.identity == Some(Identity::AutoIncrement) {
        s.push_str(" AUTO_INCREMENT");
    }
    if let Some(on_update) = &c.on_update {
        s.push_str(&format!(" ON UPDATE {on_update}"));
    }
    if let Some(comment) = &c.comment {
        s.push_str(&format!(" COMMENT {}", d.literal(comment)));
    }
    s
}

fn place(d: &Diff, c: &ColumnDiff) -> String {
    match &c.after {
        Some(name) => format!(" AFTER {}", d.ident(name)),
        None => " FIRST".into(),
    }
}

fn index_statement(d: &Diff, k: &KeyDiff, table: &str) -> String {
    let KeyKind::Index { unique, method } = &k.kind else { return String::new() };
    let unique = if *unique { "UNIQUE " } else { "" };
    let using = method.as_ref().map(|m| format!(" USING {m}")).unwrap_or_default();
    format!("CREATE {unique}INDEX {} ON {table} ({}){using}", d.ident(&k.name), d.list(&k.columns))
}

fn named_constraint(d: &Diff, k: &KeyDiff, body: &str) -> String {
    match k.role {
        KeyRole::Primary => body.to_string(),
        _ => format!("CONSTRAINT {} {body}", d.ident(&k.name)),
    }
}

fn create(d: &Diff) -> Vec<AlterStep> {
    let mut parts: Vec<String> = d.columns.iter().map(|c| definition(d, c.now)).collect();
    let mut lines = vec![DraftLine::Table];
    lines.extend(d.columns.iter().map(|c| DraftLine::Column(c.line)));
    for k in &d.key_adds {
        if let Some(body) = d.constraint_body(k) {
            parts.push(named_constraint(d, k, &body));
            lines.push(DraftLine::Key(k.line));
        }
    }
    let comment = d.table_comment().flatten().map(|c| format!(" COMMENT = {}", d.literal(c))).unwrap_or_default();
    let mut steps = vec![step(
        format!("CREATE TABLE {} (\n  {}\n){comment}", d.table(), parts.join(",\n  ")),
        vec![Change::CreateTable { name: d.draft.name().to_string() }],
        lines,
        vec![],
    )];
    for k in d.key_adds.iter().filter(|k| k.role == KeyRole::Index) {
        steps.push(step(index_statement(d, k, &d.table()), vec![d.add_key_change(k)], vec![DraftLine::Key(k.line)], vec![]));
    }
    steps
}

fn change(d: &Diff) -> Vec<AlterStep> {
    let mut steps = Vec::new();
    let old = d.old_table();
    let table = d.table();
    // An index or unique whose every column goes, goes with them: dropped
    // first, MySQL could refuse (an auto_increment column must stay a key).
    // A unique over several columns is dropped first (MariaDB error 1072).
    let with_columns = |k: &KeyDiff| {
        k.gone_with_columns
            && (matches!(k.role, KeyRole::Primary | KeyRole::Index) || (k.role == KeyRole::Unique && k.columns.len() == 1))
    };
    for k in d.key_drops.iter().filter(|k| !with_columns(k)) {
        let name = d.ident(&k.name);
        let clause = match k.role {
            KeyRole::Primary => "DROP PRIMARY KEY".to_string(),
            KeyRole::Unique | KeyRole::Index => format!("DROP INDEX {name}"),
            KeyRole::Foreign => format!("DROP FOREIGN KEY {name}"),
            KeyRole::Check if mariadb(d) => format!("DROP CONSTRAINT {name}"),
            KeyRole::Check => format!("DROP CHECK {name}"),
        };
        steps.push(step(format!("ALTER TABLE {old} {clause}"), vec![d.drop_key_change(k)], vec![DraftLine::Key(k.line)], vec![]));
    }
    if let Some((from, to)) = d.renamed_table() {
        steps.push(step(
            format!("ALTER TABLE {old} RENAME TO {table}"),
            vec![Change::RenameTable { from: from.to_string(), to: to.to_string() }],
            vec![DraftLine::Table],
            vec![],
        ));
    }

    let renames = has_rename_column(&d.draft.base().version);
    let (mut parts, mut changes, mut lines) = (Vec::new(), Vec::new(), Vec::new());
    for c in &d.columns {
        // AFTER names a column as renamed or added by this statement. Live
        // (MariaDB): `live_mysql_quotes_defaults_and_places_survive`. verify: MySQL.
        match c.was {
            None => {
                let place = if c.last { String::new() } else { place(d, c) };
                parts.push(format!("ADD COLUMN {}{place}", definition(d, c.now)));
            }
            Some(was) => {
                let place = if c.moved { place(d, c) } else { String::new() };
                if c.renamed() && !c.redefined() && !c.moved && renames {
                    parts.push(format!("RENAME COLUMN {} TO {}", d.ident(&was.name), d.ident(&c.now.name)));
                } else if c.renamed() {
                    parts.push(format!("CHANGE COLUMN {} {}{place}", d.ident(&was.name), definition(d, c.now)));
                } else {
                    parts.push(format!("MODIFY COLUMN {}{place}", definition(d, c.now)));
                }
            }
        }
        changes.extend(d.column_changes(c));
        lines.push(DraftLine::Column(c.line));
    }
    if let Some(comment) = d.table_comment() {
        parts.push(format!("COMMENT = {}", d.literal(comment.unwrap_or_default())));
        changes.push(Change::TableComment { now: comment.map(str::to_string) });
        lines.push(DraftLine::Table);
    }
    for k in &d.key_renames {
        let from = k.from.clone().unwrap_or_default();
        parts.push(format!("RENAME INDEX {} TO {}", d.ident(&from), d.ident(&k.name)));
        changes.push(Change::RenameKey { from, to: k.name.clone() });
        lines.push(DraftLine::Key(k.line));
    }
    if !parts.is_empty() {
        let effects = copy_effects(d, d.columns.iter().any(|c| copies(d, c)));
        steps.push(step(format!("ALTER TABLE {table}\n  {}", parts.join(",\n  ")), changes, lines, effects));
    }

    for k in &d.key_adds {
        let sql = match d.constraint_body(k) {
            Some(body) => format!("ALTER TABLE {table} ADD {}", named_constraint(d, k, &body)),
            None => index_statement(d, k, &table),
        };
        // A foreign key is checked by copying; so is a check on MariaDB.
        let copying = k.role == KeyRole::Foreign || (k.role == KeyRole::Check && mariadb(d));
        let mut effects = copy_effects(d, copying);
        effects.extend(prefix(d, k));
        steps.push(step(sql, vec![d.add_key_change(k)], vec![DraftLine::Key(k.line)], effects));
    }

    if !d.dropped.is_empty() {
        let parts: Vec<String> = d.dropped.iter().map(|c| format!("DROP COLUMN {}", d.ident(&c.name()))).collect();
        let mut changes: Vec<Change> = d.dropped.iter().map(|c| Change::DropColumn { column: c.name() }).collect();
        let mut lines: Vec<DraftLine> = d.dropped.iter().map(|c| DraftLine::Column(c.line)).collect();
        for k in d.key_drops.iter().filter(|k| with_columns(k)) {
            changes.push(d.drop_key_change(k));
            lines.push(DraftLine::Key(k.line));
        }
        steps.push(step(
            format!("ALTER TABLE {table}\n  {}", parts.join(",\n  ")),
            changes,
            lines,
            d.dropped.iter().map(|c| d.drop_effect(c)).collect(),
        ));
    }
    steps
}
