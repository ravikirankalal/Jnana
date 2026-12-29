//! What is offered under an open cell, as far as it is typed: types (grouped
//! by whether a column's values fit them), what a key can point to, columns of
//! a key, referential rules and identity.
//!
//! Not here: the list's look (`jnana_ui::system::PickList`), choosing in it
//! (`typing`), whether a type fits (`jnana_db::alter`).

use jnana_db::alter::{Draft, DraftLine, FitContext, KeyTarget, Offer, Risk, TypeFit, Unfit};
use jnana_ui::system::TypeFamily;

use super::grid::{self, At, Part, Sheet};

/// The types of this table's columns listed before the server's own.
const USED: usize = 3;

const NEED_LENGTH: [&str; 5] = ["varchar", "varbinary", "VARCHAR2", "NVARCHAR2", "RAW"];
const EXACT: [&str; 3] = ["numeric", "decimal", "NUMBER"];

/// What stands in an entry for something to be typed.
const PLACEHOLDERS: [&str; 2] = ["(n)", "(p,s)"];

/// The groups of a list of types for a column that has values.
const FITS: [&str; 3] = ["Every value fits", "Depends on the values", "Can’t be converted as it is"];

/// Why a type whose numbers weren't typed can't be kept; `None` for a whole
/// one.
pub(super) fn not_whole(value: &str) -> Option<&'static str> {
    if value.ends_with("(n)") || value.ends_with("()") {
        Some("a number for n")
    } else {
        value.ends_with("(p,s)").then_some("numbers for p and s")
    }
}

/// The part of `label` that has to be typed over, inside its brackets.
pub(super) fn to_type(label: &str) -> Option<std::ops::Range<usize>> {
    let found = PLACEHOLDERS.iter().find(|placeholder| label.ends_with(*placeholder))?;
    Some(label.len() - found.len() + 1..label.len() - 1)
}

/// The target with its schema written ("public.couriers.id"), which finds it
/// too.
pub(super) fn full(target: &KeyTarget) -> String {
    match target.columns.as_slice() {
        [column] => format!("{}.{}.{column}", target.schema, target.table),
        columns => format!("{}.{} ({})", target.schema, target.table, columns.join(", ")),
    }
}

/// One entry of the list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Choice {
    pub group: String,
    pub label: String,
    pub detail: String,
    /// The label is a data type, or a column of one.
    pub family: Option<TypeFamily>,
    /// It can be chosen and won't do as things are.
    pub unfit: bool,
}

fn choice(group: &str, label: &str, detail: &str) -> Choice {
    Choice { group: group.into(), label: label.into(), detail: detail.into(), family: None, unfit: false }
}

/// The part of a key's columns that is being typed, and what stands before it.
pub(super) fn last_part(text: &str) -> (&str, &str) {
    match text.rfind(',') {
        Some(comma) => (&text[..=comma], text[comma + 1..].trim()),
        None => ("", text.trim()),
    }
}

/// The line under the list.
pub(super) fn note(at: At) -> Option<&'static str> {
    match (at.sheet, at.cell, grid::part(at)) {
        (Sheet::Columns, grid::KIND, _) => Some("Any type can be typed, and more: numeric(8,3) not null default 0"),
        (Sheet::Columns, grid::TARGET, _) | (_, _, Some(Part::Target)) => Some("Only columns a key can point to are listed."),
        (_, _, Some(Part::Over)) => Some("A comma adds the next, ↵ is done. Order counts."),
        _ => None,
    }
}

/// What may happen to the values.
fn risk(risk: Risk, cut: bool) -> &'static str {
    match risk {
        Risk::Longer if cut => "longer text is cut",
        Risk::Longer => "too long is refused",
        Risk::OutOfRange => "too large is refused",
        Risk::Rounded => "rounded",
        Risk::Cut => "part is cut off",
        Risk::Parsed => "must read as one",
        Risk::HasValues => "only while the column is empty",
        Risk::Constrained => "its condition must hold",
    }
}

/// Why the server won't.
pub(super) fn unfit(why: &Unfit) -> String {
    match why {
        Unfit::NeedsUsing => "needs a USING".into(),
        Unfit::NeedsEmpty => "only while the column is empty".into(),
        Unfit::TargetType { table, column, type_sql } => format!("{table}.{column} is {type_sql}"),
        Unfit::Referenced { table } => format!("{table} points at it"),
        Unfit::Identity => "it is numbered by the server".into(),
        Unfit::Default => "its default isn’t one".into(),
        Unfit::UsedByView => "a view uses it".into(),
        Unfit::UsedBy { name, .. } => format!("{name} uses it"),
    }
}

/// The name a placeholder stands for, which is what is asked about.
fn bare(label: &str) -> &str {
    PLACEHOLDERS.iter().find_map(|placeholder| label.strip_suffix(placeholder)).unwrap_or(label)
}

/// What the list of types is asked with.
pub(super) struct Asked<'a> {
    pub targets: &'a [KeyTarget],
    pub context: FitContext<'a>,
    /// Text over a shorter limit is refused, never cut.
    pub refuses_longer: bool,
    /// The column's type is one the user chose, not the one it was added with.
    pub chosen: bool,
}

/// The types for a column: those of this table first, then the server's.
/// With values in it they stand by what becomes of those.
fn types(draft: &Draft, offer: &Offer, asked: &Asked, id: jnana_db::alter::LineId, typed: &str) -> Vec<Choice> {
    let was = draft.column_was(id).map(|was| was.type_sql.clone());
    let mut found: Vec<Choice> = Vec::new();
    if let Some(was) = &was {
        found.push(choice("In this table", was, "now"));
    }
    let mut used = 0;
    for column in draft.columns().iter().filter(|column| column.id != id && !column.dropped) {
        let kind = &column.value.type_sql;
        let fits = !kind.is_empty() && kind.to_lowercase().starts_with(typed);
        if fits && used < USED && found.iter().all(|choice| choice.label != *kind) {
            used += 1;
            found.push(choice("In this table", kind, &column.value.name));
        }
    }
    let mut push = |group: &str, label: &str, detail: &str| {
        if found.iter().all(|choice| choice.label != label) {
            found.push(choice(group, label, detail));
        }
    };
    for kind in offer.types {
        // Some are no type without their length, some can be given one.
        if NEED_LENGTH.contains(&kind.name) {
            push("Types", &format!("{}(n)", kind.name), kind.hint);
        } else {
            push("Types", kind.name, kind.hint);
        }
        if EXACT.contains(&kind.name) {
            push("Types", &format!("{}(p,s)", kind.name), "type the digits");
        }
        if kind.name == "character varying" {
            push("Types", "character varying(n)", "type the length");
        }
        for usual in kind.usual {
            push("Types", usual, "");
        }
    }
    for own in &draft.base().own_types {
        push("Of this database", own, "");
    }
    found.retain(|choice| choice.label.to_lowercase().starts_with(typed));
    for choice in &mut found {
        choice.family = Some(TypeFamily::of(bare(&choice.label)));
    }
    if was.is_none() {
        return found;
    }
    let mut grouped: Vec<(usize, Choice)> = found
        .into_iter()
        .map(|mut choice| {
            let group = match draft.type_fit(id, bare(&choice.label), &asked.context) {
                TypeFit::Fits => 0,
                TypeFit::DependsOnValues(what) => {
                    choice.detail = risk(what, !asked.refuses_longer).into();
                    1
                }
                TypeFit::Unknown => {
                    choice.detail = "the server decides".into();
                    1
                }
                TypeFit::WontConvert(why) => {
                    choice.detail = unfit(&why);
                    choice.unfit = true;
                    2
                }
            };
            choice.group = FITS[group].into();
            (group, choice)
        })
        .collect();
    grouped.sort_by_key(|(group, _)| *group);
    grouped.into_iter().map(|(_, choice)| choice).collect()
}

/// `typed`: what the user has typed, lower case; empty while the cell's own
/// value stands in the field.
pub(super) fn choices(draft: &Draft, offer: &Offer, asked: &Asked, at: At, typed: &str) -> Vec<Choice> {
    let targets = asked.targets;
    match (at.sheet, at.cell, grid::part(at), grid::line(draft, offer, at)) {
        (Sheet::Columns, grid::KIND, _, Some(DraftLine::Column(id))) => types(draft, offer, asked, id, typed),
        (Sheet::Columns, grid::TARGET, _, Some(DraftLine::Column(id))) => {
            let Some(column) = draft.column(id) else { return Vec::new() };
            let (kind, name) = (column.value.type_sql.as_str(), column.value.name.as_str());
            // A column added now takes the type of what it points to.
            let free = column.from.is_none() && !asked.chosen;
            let alike = if free { "Its type comes with it".to_string() } else { format!("{kind}, like {name}") };
            let mut found: Vec<Choice> = Vec::new();
            let mut others: Vec<Choice> = Vec::new();
            let fits = |target: &&KeyTarget| {
                let label = grid::target_label(draft, &target.schema, &target.table, &target.columns);
                target.columns.len() == 1 && (label.to_lowercase().contains(typed) || full(target).to_lowercase().contains(typed))
            };
            for target in targets.iter().filter(fits) {
                let label = grid::target_label(draft, &target.schema, &target.table, &target.columns);
                let key = if target.primary { "primary key" } else { "unique" };
                let of = target.types.first().map(String::as_str).unwrap_or_default();
                let family = Some(TypeFamily::of(of));
                if free || of.eq_ignore_ascii_case(kind) {
                    found.push(Choice { family, ..choice(&alike, &label, key) });
                } else {
                    others.push(Choice { family, unfit: true, ..choice("Of another type", &label, &format!("is {of}")) });
                }
            }
            found.extend(others);
            found
        }
        (_, _, Some(Part::Target), _) => targets
            .iter()
            .filter_map(|target| {
                let label = grid::target_label(draft, &target.schema, &target.table, &target.columns);
                let fits = label.to_lowercase().contains(typed) || full(target).to_lowercase().contains(typed);
                fits.then(|| choice("Points to", &label, if target.primary { "primary key" } else { "unique" }))
            })
            .collect(),
        (_, _, Some(Part::Over), _) => {
            let (before, part) = last_part(typed);
            let taken: Vec<String> = before.split(',').map(|name| name.trim().to_lowercase()).collect();
            draft
                .columns()
                .iter()
                .filter(|column| !column.dropped && !column.value.name.is_empty())
                .filter(|column| {
                    let name = column.value.name.to_lowercase();
                    name.contains(part) && !taken.contains(&name)
                })
                .map(|column| Choice {
                    family: Some(TypeFamily::of(&column.value.type_sql)),
                    ..choice("Columns", &column.value.name, &column.value.type_sql)
                })
                .collect()
        }
        (_, _, Some(Part::Rule), _) => grid::rules(offer)
            .into_iter()
            .filter(|(_, word)| word.to_lowercase().contains(typed))
            .map(|(_, word)| choice("When the row it points to is deleted", word, ""))
            .collect(),
        (Sheet::Columns, grid::DEFAULT, _, Some(DraftLine::Column(id))) => grid::identity_word(draft, offer, id)
            .filter(|word| word.starts_with(typed))
            .map(|word| vec![choice("The database fills it", word, "numbered by the server")])
            .unwrap_or_default(),
        _ => Vec::new(),
    }
}
