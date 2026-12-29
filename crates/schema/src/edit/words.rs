//! Every sentence the page says about the draft: what each change does, what
//! it costs or loses, what a check found, why a line can't be planned, and
//! why the user can't apply.
//!
//! Not here: where they are said (`sheets`, `runs`, `view`).

use jnana_db::Engine;
use jnana_db::alter::{
    AlterPlan, Change, CheckAnswer, CheckWhat, ConflictWhy, DependentKind, Draft, DraftCheck, DraftLine, Effect, KeyKind, KeyRole, OnDelete, Problem,
    ProblemWhat, RebaseNote, Rights,
};
use jnana_ui::system::{DiffKind, Tone};

pub(super) const ALL_OR_NOTHING: &str = "All or nothing: it runs in one transaction. If a statement fails, the table stays as it was.";

/// What a failure would leave behind, said above more than one statement.
pub(super) fn before_running(engine: Engine, version: &str, all_or_nothing: bool, statements: usize) -> Option<String> {
    if all_or_nothing {
        return Some(ALL_OR_NOTHING.into());
    }
    (statements > 1).then(|| format!("{} can’t undo a statement that has run. If one fails, those before it stay.", server_name(engine, version)))
}

pub(super) fn server_name(engine: Engine, version: &str) -> &'static str {
    if engine == Engine::MySql && version.contains("MariaDB") { "MariaDB" } else { engine.label() }
}

/// "48,200".
pub(super) fn number(n: i64) -> String {
    let digits = n.unsigned_abs().to_string();
    let mut grouped = String::new();
    for (at, digit) in digits.chars().enumerate() {
        if at > 0 && (digits.len() - at) % 3 == 0 {
            grouped.push(',');
        }
        grouped.push(digit);
    }
    if n < 0 { format!("-{grouped}") } else { grouped }
}

fn size(bytes: i64) -> String {
    let mut size = bytes as f64;
    let mut unit = "bytes";
    for larger in ["KB", "MB", "GB", "TB"] {
        if size < 1024. {
            break;
        }
        size /= 1024.;
        unit = larger;
    }
    format!("about {size:.0} {unit}")
}

pub(super) fn counted(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

pub(super) fn rule(rule: OnDelete) -> &'static str {
    match rule {
        OnDelete::NoAction => "refuse (NO ACTION)",
        OnDelete::Restrict => "refuse (RESTRICT)",
        OnDelete::Cascade => "delete too (CASCADE)",
        OnDelete::SetNull => "set to nothing (SET NULL)",
        OnDelete::SetDefault => "set to default (SET DEFAULT)",
    }
}

/// The platform's key for a shortcut, as written before the key.
pub(super) fn secondary() -> &'static str {
    if cfg!(target_os = "macos") { "⌘" } else { "Ctrl+" }
}

/// Whether `typed` names the rule: in full, in plain words or as SQL.
pub(super) fn names_rule(typed: &str, of: OnDelete) -> bool {
    let full = rule(of);
    let (plain, sql) = full.split_once(" (").unwrap_or((full, ""));
    let typed = typed.trim();
    [full, plain, sql.trim_end_matches(')')].iter().any(|name| typed.eq_ignore_ascii_case(name))
}

/// What MySQL and MariaDB put in the rows of a new required column.
fn zero_of(type_sql: &str) -> &'static str {
    let kind = type_sql.to_ascii_lowercase();
    let is = |starts: &[&str]| starts.iter().any(|start| kind.starts_with(start));
    if is(&["int", "bigint", "smallint", "tinyint", "mediumint", "integer", "decimal", "numeric", "float", "double", "real", "bool", "bit"]) {
        "0"
    } else if is(&["datetime", "timestamp"]) {
        "0000-00-00 00:00:00"
    } else if is(&["date"]) {
        "0000-00-00"
    } else if is(&["char", "varchar", "text", "tinytext", "mediumtext", "longtext"]) {
        "''"
    } else if is(&["enum"]) {
        "its first value"
    } else {
        "0, '' or a zero date"
    }
}

/// What a check would have told.
fn unchecked(what: &CheckWhat) -> String {
    match what {
        CheckWhat::Nulls { column } => format!("whether any {column} is empty"),
        CheckWhat::TooLong { column, limit } => format!("whether any {column} is longer than {limit}"),
        CheckWhat::HasValues { column } | CheckWhat::TypeNeedsEmpty { column, .. } => format!("whether {column} is empty"),
        CheckWhat::Duplicates { columns } => format!("whether ({}) repeats", columns.join(", ")),
        CheckWhat::Failing { condition } => format!("whether every row meets {condition}"),
        CheckWhat::Orphans { columns, table } => format!("whether every {} is in {table}", columns.join(", ")),
        CheckWhat::NewNotNull { .. } | CheckWhat::NewRepeats { .. } => "whether the table has rows".into(),
        CheckWhat::ViewsUsing { .. } => "which views use it".into(),
    }
}

fn role(role: KeyRole) -> &'static str {
    match role {
        KeyRole::Primary => "primary key",
        KeyRole::Unique => "unique constraint",
        KeyRole::Foreign => "foreign key",
        KeyRole::Check => "check",
        KeyRole::Index => "index",
    }
}

/// Whether the user made it: what only goes with a dropped column is said,
/// not counted.
pub(super) fn is_the_users(change: &Change) -> bool {
    !matches!(change, Change::DropDependent { .. })
}

/// How many changes of the user's the plan makes.
pub(super) fn users_changes(plan: &AlterPlan) -> usize {
    plan.steps.iter().flat_map(|step| &step.changes).filter(|change| is_the_users(change)).count()
}

fn dependent(kind: DependentKind) -> &'static str {
    match kind {
        DependentKind::Index => "index",
        DependentKind::Constraint => "constraint",
        DependentKind::Statistics => "statistics",
        DependentKind::Sequence => "sequence",
        DependentKind::Policy => "policy",
        DependentKind::Trigger => "trigger",
        DependentKind::GeneratedColumn => "generated column",
    }
}

/// One change of the plan, in words.
pub(super) fn change(draft: &Draft, change: &Change) -> (DiffKind, String) {
    use DiffKind::{Delete, Edit, Insert};
    match change {
        Change::CreateTable { name } => (Insert, format!("Create {name}")),
        Change::RenameTable { from, to } => (Edit, format!("Rename {from} to {to}")),
        Change::TableComment { now: Some(_) } => (Edit, "Change the table’s comment".into()),
        Change::TableComment { now: None } => (Edit, "Remove the table’s comment".into()),
        Change::AddColumn { column, .. } => (Insert, format!("Add {column}")),
        Change::DropColumn { column } => (Delete, format!("Drop {column}")),
        Change::RenameColumn { from, to } => (Edit, format!("Rename {from} to {to}")),
        Change::ColumnType { column, from, to } => (Edit, format!("Change {column} from {from} to {to}")),
        Change::NotNull { column, not_null: true } => (Edit, format!("Require a value in {column}")),
        Change::NotNull { column, not_null: false } => (Edit, format!("Allow no value in {column}")),
        Change::Default { column, now: Some(value), .. } => (Edit, format!("Set the default of {column} to {value}")),
        Change::Default { column, now: None, .. } => (Edit, format!("Remove the default of {column}")),
        Change::Identity { column, now: true } => (Edit, format!("Let the database number {column}")),
        Change::Identity { column, now: false } => (Edit, format!("Stop numbering {column}")),
        Change::ColumnComment { column, .. } => (Edit, format!("Change the comment of {column}")),
        Change::MoveColumn { column, after: Some(after) } => (Edit, format!("Move {column} after {after}")),
        Change::MoveColumn { column, after: None } => (Edit, format!("Move {column} first")),
        Change::AddKey { name, role: KeyRole::Primary, columns } => (Insert, format!("Make ({}) the primary key, {name}", columns.join(", "))),
        Change::AddKey { name, role: KeyRole::Foreign, columns } => {
            let target = draft.keys().iter().find_map(|key| match &key.value.kind {
                KeyKind::Foreign(to) if draft.key_name(key.id) == *name => Some(super::grid::target_label(draft, &to.schema, &to.table, &to.columns)),
                _ => None,
            });
            match target {
                Some(target) => (Insert, format!("Point {} to {target}", columns.join(", "))),
                None => (Insert, format!("Add foreign key {name}")),
            }
        }
        Change::AddKey { name, role: what, .. } => (Insert, format!("Add {} {name}", role(*what))),
        Change::DropKey { name, role: what, .. } => (Delete, format!("Drop {} {name}", role(*what))),
        Change::RenameKey { from, to } => (Edit, format!("Rename {from} to {to}")),
        Change::DropDependent { kind, name, .. } => (Delete, format!("Also drops the {} {name}, which uses it.", dependent(*kind))),
    }
}

/// What a statement costs or loses.
pub(super) fn effect(effect: &Effect, plan: &AlterPlan) -> (Tone, String) {
    let all_or_nothing = plan.all_or_nothing;
    match effect {
        Effect::IndexesPrefix { column, chars } => {
            let server = server_name(plan.engine, &plan.base.version);
            (Tone::Warning, format!("{server} will index only the first {chars} characters of {column}."))
        }
        Effect::DeletesValues { rows, .. } => {
            let rows = rows.map(|rows| format!(" in about {} rows", number(rows))).unwrap_or_default();
            let after = if all_or_nothing { "After COMMIT they" } else { "They" };
            (Tone::Danger, format!("Deletes its values{rows}. {after} can’t be brought back."))
        }
        Effect::RewritesTable { size_bytes } => {
            let size = size_bytes.map(|bytes| format!(" ({})", size(bytes))).unwrap_or_default();
            (Tone::Warning, format!("Rewrites the table{size}; nobody can read or write it meanwhile"))
        }
        Effect::CopiesTable { size_bytes, writes_wait } => {
            let size = size_bytes.map(|bytes| format!(" ({})", size(bytes))).unwrap_or_default();
            let writes = if *writes_wait { "writes wait" } else { "writes go on" };
            (if *writes_wait { Tone::Warning } else { Tone::Muted }, format!("Copies the table{size}; it can be read meanwhile, and {writes}"))
        }
        Effect::ReadsTable { .. } => (Tone::Warning, "Reads the whole table; writes wait meanwhile".into()),
        Effect::WillBeRefused { kind, name, .. } => (Tone::Danger, format!("Will be refused: the {} {name} uses it.", dependent(*kind))),
        Effect::WontConvert { from, to, .. } => {
            (Tone::Danger, format!("PostgreSQL can’t turn {from} into {to} by itself; it needs a USING, which can be run in a terminal."))
        }
        Effect::BlocksWrites => (Tone::Warning, "Writes to the table wait until it is built".into()),
    }
}

pub(super) const PRIMARY_GOES: &str = "The primary key goes with it. Without one, rows of this table can’t be edited in Jnana.";

pub(super) fn refused_drop(tables: &[String]) -> String {
    let points = if tables.len() == 1 { "points" } else { "point" };
    format!("{} {points} to it, so the drop will be refused.", tables.join(", "))
}

/// What a check found, `None` where nothing stands in the way. `dropped`:
/// its line is to be dropped. `too_long_refused`: the engine refuses text over
/// a shorter limit, and never cuts it.
pub(super) fn check(draft: &Draft, check: &DraftCheck, answer: &CheckAnswer, dropped: bool, too_long_refused: bool) -> Option<String> {
    let engine = draft.base().engine;
    let refused = ", so this will be refused.";
    match (answer, &check.what) {
        (CheckAnswer::Count(0), _) => None,
        (CheckAnswer::Names(names), _) if names.is_empty() => None,
        (CheckAnswer::TooSlow, what) => Some(format!("Not checked: {}. The table is large.", unchecked(what))),
        (CheckAnswer::Failed(why), _) => Some(format!("Couldn’t check: {why}")),
        (CheckAnswer::Count(n), what) => {
            let rows = |one: &str, many: &str| {
                if *n == 1 { format!("1 row {one}") } else { format!("{} rows {many}", number(*n as i64)) }
            };
            Some(match what {
                CheckWhat::Nulls { column } => format!("{}{refused}", rows(&format!("has no {column}"), &format!("have no {column}"))),
                CheckWhat::TooLong { limit, .. } => {
                    let values = if *n == 1 { "1 value is".to_string() } else { format!("{} values are", number(*n as i64)) };
                    let end = if too_long_refused { refused } else { ", and will be cut to it." };
                    format!("{values} longer than {limit}{end}")
                }
                CheckWhat::HasValues { column } => format!(
                    "{} a value in {column}. Oracle refuses to narrow a number as soon as the column has values.",
                    rows("has", "have")
                ),
                CheckWhat::TypeNeedsEmpty { column, from, to } => format!(
                    "{} a value in {column}. Oracle changes {from} to {to} only while the column is empty.",
                    rows("has", "have")
                ),
                CheckWhat::NewNotNull { column, refused: true } if engine == Engine::MySql => {
                    let (table, server) = (&draft.base().name, server_name(engine, &draft.base().version));
                    let kind = draft.columns().iter().find(|c| c.value.name == *column).map(|c| c.value.type_sql.to_ascii_lowercase());
                    if kind.is_some_and(|k| k.starts_with("date") || k.starts_with("timestamp")) {
                        format!(
                            "{table} has rows, and {server} takes no zero date (NO_ZERO_DATE): give {column} a default, or allow it to be empty first, or this will be refused."
                        )
                    } else {
                        format!(
                            "{table} has rows, and {server} makes up no geometry: allow {column} to be empty first and fill it, or this will be refused."
                        )
                    }
                }
                CheckWhat::NewNotNull { column, refused: true } => {
                    format!("{} has rows: give {column} a default, or this will be refused.", draft.base().name)
                }
                CheckWhat::NewNotNull { column, refused: false } => {
                    let kind = draft.columns().iter().find(|c| c.value.name == *column).map(|c| c.value.type_sql.as_str());
                    let (table, server) = (&draft.base().name, server_name(engine, &draft.base().version));
                    // MySQL's json is its own type; MariaDB's is text.
                    let value = match kind {
                        Some(k) if k.eq_ignore_ascii_case("json") && !server.starts_with("MariaDB") => "JSON null",
                        kind => kind.map_or("0, '' or a zero date", zero_of),
                    };
                    format!("{table} has rows: {server} gives them {value} in {column}. Give it a default to choose the value.")
                }
                CheckWhat::NewRepeats { columns } => format!("Every row gets the same {}{refused}", columns.join(", ")),
                CheckWhat::Duplicates { columns } => {
                    let values = if *n == 1 { "1 value of".to_string() } else { format!("{} values of", number(*n as i64)) };
                    let occur = if *n == 1 { "occurs" } else { "occur" };
                    format!("{values} ({}) {occur} more than once{refused}", columns.join(", "))
                }
                CheckWhat::Failing { condition } => {
                    let meet = format!("meet {condition}");
                    format!("{}{refused}", rows(&format!("doesn’t {meet}"), &format!("don’t {meet}")))
                }
                CheckWhat::Orphans { columns, table } => {
                    let (name, columns) = (&draft.base().name, columns.join(", "));
                    let rows = if *n == 1 { format!("1 row of {name} has") } else { format!("{} rows of {name} have", number(*n as i64)) };
                    format!("{rows} a {columns} that {table} doesn’t have.")
                }
                CheckWhat::ViewsUsing { .. } => return None,
            })
        }
        (CheckAnswer::Names(names), _) => {
            let then = match (engine, dropped) {
                (Engine::Postgres, true) => "PostgreSQL will refuse the drop.",
                (Engine::Postgres, false) => "PostgreSQL renames it in them too.",
                _ => "They stop working.",
            };
            let views = if names.len() == 1 { "the view" } else { "the views" };
            Some(format!("Used by {views} {}. {then}", names.join(", ")))
        }
    }
}

/// Why a line can't be planned.
pub(super) fn problem(draft: &Draft, problem: &Problem) -> String {
    let (line, new_table) = (problem.line, draft.is_new_table());
    let conflict = draft.conflicts().iter().find(|conflict| conflict.line == line).map(|conflict| conflict.why);
    let points_nowhere = match line {
        DraftLine::Key(id) => draft.key(id).is_some_and(|key| matches!(&key.value.kind, KeyKind::Foreign(to) if to.table.is_empty())),
        _ => false,
    };
    // No wildcard arm: a new variant has to get its words.
    match &problem.what {
        ProblemWhat::ColumnCount if points_nowhere => "Choose what it points to.".into(),
        ProblemWhat::NameMissing if new_table && line == DraftLine::Table => "Name the table to create it.".into(),
        ProblemWhat::NameMissing => "It needs a name.".into(),
        ProblemWhat::ColumnDropped { column } => format!("{column} is dropped."),
        ProblemWhat::NameTaken if matches!(line, DraftLine::Column(_)) => "Another column has this name.".into(),
        ProblemWhat::NameTaken => "Another key or index has this name.".into(),
        ProblemWhat::TypeMissing => "It needs a type.".into(),
        ProblemWhat::NoColumns => "It needs at least one column.".into(),
        ProblemWhat::NoCondition => "It needs a condition.".into(),
        ProblemWhat::ColumnCount => "It needs as many columns as it points to.".into(),
        ProblemWhat::NoColumnsInTable => "A table needs at least one column.".into(),
        ProblemWhat::Conflict => self::conflict(conflict).into(),
        ProblemWhat::IdentityNotAdded => "Oracle can’t make an existing column an identity column.".into(),
        ProblemWhat::TableReadOnly => "The table is read-only: its columns can’t be dropped or renamed, nor the table renamed.".into(),
    }
}

pub(super) fn conflict(why: Option<ConflictWhy>) -> &'static str {
    match why {
        Some(ConflictWhy::Gone) => "It is no longer on the server: take the change back.",
        Some(ConflictWhy::NameTaken) => "The name is now taken on the server.",
        Some(ConflictWhy::Changed) | None => "It changed on the server: redo the change or take it back.",
    }
}

/// What differs on the server from what the draft was made on.
pub(super) fn rebased(note: &RebaseNote) -> Option<String> {
    Some(match note {
        RebaseNote::ColumnAdded(name) | RebaseNote::KeyAdded(name) => format!("{name} was added by someone else."),
        RebaseNote::ColumnRemoved(name) | RebaseNote::KeyRemoved(name) => format!("{name} was dropped by someone else."),
        RebaseNote::ColumnChanged(name) | RebaseNote::KeyChanged(name) => format!("{name} was changed by someone else."),
        RebaseNote::TableCommentChanged => "The table’s comment was changed by someone else.".into(),
        RebaseNote::Differs { name, there, .. } => format!("{name} was made differently: the server has {there}."),
        RebaseNote::AlreadyThere(_) => return None,
    })
}

/// Why the signed-in user can't run it. `name`: the table, `schema`: its
/// schema.
pub(super) fn rights(rights: &Rights, schema: &str, name: &str, new_table: bool, connection: &str) -> Option<String> {
    match rights {
        Rights::Allowed | Rights::Unknown => None,
        Rights::NotOwner { owner } => Some(format!("Only {owner} can change {name}.")),
        Rights::Missing { privilege } if new_table => Some(format!("You need the {privilege} privilege to create a table in {schema}.")),
        Rights::Missing { privilege } => Some(format!("You need the {privilege} privilege to change {name}.")),
        Rights::ReadOnly => Some(read_only(connection)),
    }
}

pub(super) fn read_only(connection: &str) -> String {
    format!("{connection} is read-only.")
}
