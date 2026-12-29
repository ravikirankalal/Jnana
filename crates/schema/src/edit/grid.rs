//! The page's sheets as lines and cells: the title, the columns, and a sheet
//! for each tab of keys; which line of the draft stands where, what each cell
//! holds and held, and what it takes from the user.
//!
//! Not here: drawing them (`sheets`), putting typed text into the draft
//! (`commit`), moving between cells (`keys`).

use jnana_db::Engine;
use jnana_db::alter::{Draft, DraftLine, ForeignRef, KeyKind, KeyLine, LineId, LineState, Locked, Offer, OnDelete, SchemaColumn, SchemaKey};

use super::words;

/// A tab under the columns. The primary key has none: it is said at its
/// columns.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Tab {
    Foreign,
    Index,
    Unique,
    Check,
}

/// The tabs, in their order; checks only where the server enforces them.
pub(super) fn tabs(offer: &Offer) -> Vec<Tab> {
    let mut tabs = vec![Tab::Foreign, Tab::Index, Tab::Unique];
    if offer.checks {
        tabs.push(Tab::Check);
    }
    tabs
}

pub(super) fn tab_of(kind: &KeyKind) -> Option<Tab> {
    match kind {
        KeyKind::Primary => None,
        KeyKind::Unique => Some(Tab::Unique),
        KeyKind::Foreign(_) => Some(Tab::Foreign),
        KeyKind::Check(_) => Some(Tab::Check),
        KeyKind::Index { .. } => Some(Tab::Index),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Sheet {
    /// The table's name and comment.
    Table,
    Columns,
    Keys(Tab),
}

/// A cell: its sheet, its line there and its heading.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct At {
    pub sheet: Sheet,
    pub row: usize,
    pub cell: usize,
}

pub(super) fn at(sheet: Sheet, row: usize, cell: usize) -> At {
    At { sheet, row, cell }
}

pub(super) const TABLE_NAME: usize = 0;
pub(super) const TABLE_COMMENT: usize = 1;

pub(super) const KEY: usize = 0;
pub(super) const NAME: usize = 1;
pub(super) const KIND: usize = 2;
pub(super) const NOT_NULL: usize = 3;
pub(super) const DEFAULT: usize = 4;
pub(super) const TARGET: usize = 5;
pub(super) const COMMENT: usize = 6;

/// A key line's first cell: its columns, or a check's condition.
pub(super) const OVER: usize = 0;

/// What a cell of a key line says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Part {
    Over,
    Target,
    Rule,
    Method,
    Name,
}

/// The cells of a tab's lines.
pub(super) fn parts(tab: Tab) -> &'static [Part] {
    match tab {
        Tab::Foreign => &[Part::Over, Part::Target, Part::Rule, Part::Name],
        Tab::Index => &[Part::Over, Part::Method, Part::Name],
        Tab::Unique | Tab::Check => &[Part::Over, Part::Name],
    }
}

/// Which part the cell is, on a key's sheet.
pub(super) fn part(at: At) -> Option<Part> {
    match at.sheet {
        Sheet::Keys(tab) => parts(tab).get(at.cell).copied(),
        _ => None,
    }
}

/// Where `part` stands on the tab's lines.
pub(super) fn cell_of(tab: Tab, part: Part) -> usize {
    parts(tab).iter().position(|p| *p == part).unwrap_or(OVER)
}

/// How many cells a line of `sheet` has.
pub(super) fn width(sheet: Sheet) -> usize {
    match sheet {
        Sheet::Table => 2,
        Sheet::Columns => 7,
        Sheet::Keys(tab) => parts(tab).len(),
    }
}

/// The lines of a tab.
pub(super) fn keys<'a>(draft: &'a Draft, offer: &Offer, tab: Tab) -> Vec<&'a KeyLine> {
    if tab == Tab::Check && !offer.checks {
        return Vec::new();
    }
    draft.keys().iter().filter(|key| tab_of(&key.value.kind) == Some(tab)).collect()
}

pub(super) fn count(draft: &Draft, offer: &Offer, sheet: Sheet) -> usize {
    match sheet {
        Sheet::Table => 1,
        Sheet::Columns => draft.columns().len(),
        Sheet::Keys(tab) => keys(draft, offer, tab).len(),
    }
}

pub(super) fn line(draft: &Draft, offer: &Offer, at: At) -> Option<DraftLine> {
    match at.sheet {
        Sheet::Table => Some(DraftLine::Table),
        Sheet::Columns => draft.columns().get(at.row).map(|column| DraftLine::Column(column.id)),
        Sheet::Keys(tab) => keys(draft, offer, tab).get(at.row).map(|key| DraftLine::Key(key.id)),
    }
}

/// Where `line` stands; the primary key at its first column.
pub(super) fn place(draft: &Draft, offer: &Offer, line: DraftLine) -> Option<(Sheet, usize)> {
    let column = |id: LineId| draft.columns().iter().position(|column| column.id == id).map(|row| (Sheet::Columns, row));
    match line {
        DraftLine::Table => Some((Sheet::Table, 0)),
        DraftLine::Column(id) => column(id),
        DraftLine::Key(id) => {
            let key = draft.key(id)?;
            match tab_of(&key.value.kind) {
                Some(tab) => keys(draft, offer, tab).iter().position(|key| key.id == id).map(|row| (Sheet::Keys(tab), row)),
                None => column(key.value.columns.first()?.column),
            }
        }
    }
}

/// The column's name as wanted.
pub(super) fn column_name(draft: &Draft, id: LineId) -> String {
    draft.column(id).map(|column| column.value.name.clone()).unwrap_or_default()
}

pub(super) fn is_primary(draft: &Draft, id: LineId) -> bool {
    draft.keys().iter().any(|key| !key.dropped && key.value.kind == KeyKind::Primary && key.value.columns.iter().any(|c| c.column == id))
}

fn was_primary(draft: &Draft, was: &SchemaColumn) -> bool {
    draft.base().keys.iter().any(|key| key.kind == KeyKind::Primary && key.columns.iter().any(|c| c.name == was.name))
}

/// The foreign key over this column alone, which its cell shows.
pub(super) fn foreign_of(draft: &Draft, id: LineId) -> Option<&KeyLine> {
    draft.keys().iter().find(|key| {
        !key.dropped && matches!(key.value.kind, KeyKind::Foreign(_)) && key.value.columns.len() == 1 && key.value.columns[0].column == id
    })
}

/// What a foreign key over the column points to, for its key mark: "" for
/// none.
pub(super) fn leads_to(draft: &Draft, id: LineId) -> String {
    let key = draft.keys().iter().find(|key| !key.dropped && key.value.columns.iter().any(|c| c.column == id) && matches!(key.value.kind, KeyKind::Foreign(_)));
    match key.map(|key| &key.value.kind) {
        Some(KeyKind::Foreign(to)) => foreign_label(draft, to),
        _ => String::new(),
    }
}

fn was_foreign<'a>(draft: &'a Draft, was: &SchemaColumn) -> Option<&'a ForeignRef> {
    draft.base().keys.iter().find_map(|key| match &key.kind {
        KeyKind::Foreign(to) if key.columns.len() == 1 && key.columns[0].name == was.name => Some(to),
        _ => None,
    })
}

/// "customers.id", "audit.logins.id", "rates (a, b)".
pub(super) fn target_label(draft: &Draft, schema: &str, table: &str, columns: &[String]) -> String {
    if table.is_empty() {
        return String::new();
    }
    let table = if schema == draft.base().schema { table.to_string() } else { format!("{schema}.{table}") };
    match columns {
        [column] => format!("{table}.{column}"),
        columns => format!("{table} ({})", columns.join(", ")),
    }
}

fn foreign_label(draft: &Draft, to: &ForeignRef) -> String {
    target_label(draft, &to.schema, &to.table, &to.columns)
}

/// What a whole-number primary key's default cell offers, where it may.
pub(super) fn identity_word(draft: &Draft, offer: &Offer, id: LineId) -> Option<&'static str> {
    let column = draft.column(id)?;
    let kind = column.value.type_sql.to_lowercase();
    let whole = ["int", "bigint", "smallint", "integer", "mediumint", "tinyint"].iter().any(|start| kind.starts_with(start))
        || (draft.base().engine == Engine::Oracle && kind.starts_with("number") && !kind.contains(','));
    // Oracle can't turn a column that exists into an identity column.
    let can = draft.base().engine != Engine::Oracle || column.from.is_none() || column.value.identity.is_some();
    (whole && can && is_primary(draft, id)).then_some(offer.identity.1)
}

fn default_text(offer: &Offer, column: &SchemaColumn) -> String {
    if column.identity.is_some() { offer.identity.1.to_string() } else { column.default.clone().unwrap_or_default() }
}

fn yes_no(on: bool) -> String {
    if on { "yes".into() } else { "no".into() }
}

fn column_value(offer: &Offer, column: &SchemaColumn, cell: usize) -> String {
    match cell {
        NAME => column.name.clone(),
        KIND => column.type_sql.clone(),
        NOT_NULL => yes_no(!column.nullable),
        DEFAULT => default_text(offer, column),
        COMMENT => column.comment.clone().unwrap_or_default(),
        _ => String::new(),
    }
}

/// The text of a cell of the column line `id`.
pub(super) fn column_text(draft: &Draft, offer: &Offer, id: LineId, cell: usize) -> String {
    let Some(column) = draft.column(id) else { return String::new() };
    match cell {
        KEY => yes_no(is_primary(draft, id)),
        TARGET => match foreign_of(draft, id).map(|key| &key.value.kind) {
            Some(KeyKind::Foreign(to)) => foreign_label(draft, to),
            _ => String::new(),
        },
        _ => column_value(offer, &column.value, cell),
    }
}

/// What the server has in that cell; `None` for a new column.
pub(super) fn column_was_text(draft: &Draft, offer: &Offer, id: LineId, cell: usize) -> Option<String> {
    if draft.is_new_table() {
        return None;
    }
    let was = draft.column_was(id)?;
    Some(match cell {
        KEY => yes_no(was_primary(draft, was)),
        TARGET => was_foreign(draft, was).map(|to| foreign_label(draft, to)).unwrap_or_default(),
        _ => column_value(offer, was, cell),
    })
}

/// Whether any cell of the column line differs from the server's.
pub(super) fn column_differs(draft: &Draft, offer: &Offer, id: LineId) -> bool {
    (KEY..=COMMENT).any(|cell| column_was_text(draft, offer, id, cell).is_some_and(|was| was != column_text(draft, offer, id, cell)))
}

fn over_text(columns: impl Iterator<Item = (String, bool)>) -> String {
    columns.map(|(name, descending)| if descending { format!("{name} desc") } else { name }).collect::<Vec<_>>().join(", ")
}

/// The text of a part of the key line.
pub(super) fn key_text(draft: &Draft, key: &KeyLine, part: Part) -> String {
    match (part, &key.value.kind) {
        (Part::Over, KeyKind::Check(condition)) => condition.clone(),
        (Part::Over, _) => over_text(key.value.columns.iter().map(|c| (column_name(draft, c.column), c.descending))),
        (Part::Target, KeyKind::Foreign(to)) => foreign_label(draft, to),
        (Part::Rule, KeyKind::Foreign(to)) => words::rule(to.on_delete).into(),
        (Part::Method, KeyKind::Index { method, .. }) => method.clone().unwrap_or_default(),
        // The name it is getting is made of its columns.
        (Part::Name, _) if key.value.name.is_empty() && (key.value.columns.is_empty() && !matches!(&key.value.kind, KeyKind::Check(c) if !c.is_empty())) => {
            String::new()
        }
        (Part::Name, _) if key.value.name.is_empty() => draft.key_name(key.id),
        (Part::Name, _) => key.value.name.clone(),
        _ => String::new(),
    }
}

fn schema_key_text(draft: &Draft, key: &SchemaKey, part: Part) -> String {
    match (part, &key.kind) {
        (Part::Over, KeyKind::Check(condition)) => condition.clone(),
        (Part::Over, _) => over_text(key.columns.iter().map(|c| (c.name.clone(), c.descending))),
        (Part::Target, KeyKind::Foreign(to)) => foreign_label(draft, to),
        (Part::Rule, KeyKind::Foreign(to)) => words::rule(to.on_delete).into(),
        (Part::Method, KeyKind::Index { method, .. }) => method.clone().unwrap_or_default(),
        (Part::Name, _) => key.name.clone(),
        _ => String::new(),
    }
}

pub(super) fn key_was_text(draft: &Draft, id: LineId, part: Part) -> Option<String> {
    if draft.is_new_table() {
        return None;
    }
    draft.key_was(id).map(|was| schema_key_text(draft, was, part))
}

/// What a cell takes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Takes {
    /// Typed text; `listed`: something is offered under it.
    Typed { listed: bool },
    /// Space or a click turns it.
    Toggle,
    /// Nothing, and why where there is something to say.
    Nothing(Option<String>),
}

fn dropped(name: &str) -> Takes {
    Takes::Nothing(Some(format!("{name} is to be dropped. {}Z or the button at its end takes that back.", words::secondary())))
}

/// Why the column can only be dropped.
pub(super) fn locked_why(name: &str, locked: &Locked) -> String {
    match locked {
        Locked::Generated => format!("{name} is generated: it can be dropped, not changed."),
        Locked::Attribute(what) => format!("{name} has {what}, which Jnana can’t restate: it can be dropped, not changed."),
    }
}

pub(super) fn takes(draft: &Draft, offer: &Offer, at: At) -> Takes {
    match line(draft, offer, at) {
        Some(DraftLine::Table) => Takes::Typed { listed: false },
        Some(DraftLine::Column(id)) => {
            let Some(column) = draft.column(id) else { return Takes::Nothing(None) };
            let name = column.value.name.as_str();
            if column.dropped {
                return dropped(name);
            }
            if let Some(locked) = &column.value.locked {
                return Takes::Nothing(Some(locked_why(name, locked)));
            }
            match at.cell {
                KEY | NOT_NULL => Takes::Toggle,
                KIND | TARGET => Takes::Typed { listed: true },
                DEFAULT => Takes::Typed { listed: identity_word(draft, offer, id).is_some() },
                _ => Takes::Typed { listed: false },
            }
        }
        Some(DraftLine::Key(id)) => {
            let Some(key) = draft.key(id) else { return Takes::Nothing(None) };
            let name = key_text(draft, key, Part::Name);
            if key.dropped {
                return dropped(&name);
            }
            if let Some(definition) = &key.value.drop_only {
                return Takes::Nothing(Some(format!("{name} has something Jnana doesn’t write ({definition}): it can be dropped, not changed.")));
            }
            match part(at) {
                Some(Part::Over) => Takes::Typed { listed: !matches!(key.value.kind, KeyKind::Check(_)) },
                Some(Part::Target | Part::Rule) => Takes::Typed { listed: true },
                Some(Part::Name) => Takes::Typed { listed: false },
                Some(Part::Method) => Takes::Nothing(Some("The method is the one the index was made with.".into())),
                None => Takes::Nothing(None),
            }
        }
        None => Takes::Nothing(None),
    }
}

/// The rules an On delete cell offers: "refuse" once.
pub(super) fn rules(offer: &Offer) -> Vec<(OnDelete, &'static str)> {
    let mut rules: Vec<(OnDelete, &'static str)> = Vec::new();
    for rule in offer.on_delete {
        // Both "refuse" rules are one choice.
        let plain = |word: &str| word.split(" (").next().unwrap_or_default().to_string();
        if rules.iter().all(|(_, word)| plain(word) != plain(words::rule(*rule))) {
            rules.push((*rule, words::rule(*rule)));
        }
    }
    rules
}

/// The lines the user changed, in the page's order, for ⌥↓ and ⌥↑. A key
/// that goes with its column is told by the column.
pub(super) fn changed_places(draft: &Draft, offer: &Offer, state_of: impl Fn(DraftLine) -> LineState) -> Vec<At> {
    let mut places = Vec::new();
    if state_of(DraftLine::Table) != LineState::Unchanged {
        places.push(at(Sheet::Table, 0, TABLE_NAME));
    }
    for (row, column) in draft.columns().iter().enumerate() {
        let state = state_of(DraftLine::Column(column.id));
        if state != LineState::Unchanged || column_differs(draft, offer, column.id) {
            places.push(at(Sheet::Columns, row, NAME));
        }
    }
    for tab in tabs(offer) {
        for (row, key) in keys(draft, offer, tab).iter().enumerate() {
            if state_of(DraftLine::Key(key.id)) != LineState::Unchanged && key.dropped_with.is_none() {
                places.push(at(Sheet::Keys(tab), row, OVER));
            }
        }
    }
    places
}
