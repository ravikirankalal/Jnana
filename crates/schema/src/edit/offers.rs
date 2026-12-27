//! What is offered under an open cell, as far as it is typed: types, what a
//! key can point to, columns of a key, referential rules and identity.
//!
//! Not here: the list's look (`jnana_ui::system::PickList`), choosing in it
//! (`typing`).

use jnana_db::alter::{Draft, DraftLine, KeyTarget, Offer};

use super::grid::{self, At, Sheet};

/// What fits under a cell; typing finds the others.
pub(super) const OFFERED: usize = 8;
/// The types of this table's columns listed before the server's own.
const USED: usize = 3;

const NEED_LENGTH: [&str; 5] = ["varchar", "varbinary", "VARCHAR2", "NVARCHAR2", "RAW"];
const EXACT: [&str; 3] = ["numeric", "decimal", "NUMBER"];

/// What stands in an entry for something to be typed.
const PLACEHOLDERS: [&str; 2] = ["(n)", "(p,s)"];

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
}

fn choice(group: &str, label: &str, detail: &str) -> Choice {
    Choice { group: group.into(), label: label.into(), detail: detail.into() }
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
    match (at.sheet, at.cell) {
        (Sheet::Columns, grid::KIND) => Some("Any other type can be typed."),
        (Sheet::Columns, grid::TARGET) | (Sheet::Keys, grid::KEY_TARGET) => Some("Only columns a key can point to are listed."),
        (Sheet::Keys, grid::OVER) => Some("A comma adds the next. Order counts."),
        _ => None,
    }
}

/// `typed`: what the user has typed, lower case; empty while the cell's own
/// value stands in the field.
pub(super) fn choices(draft: &Draft, offer: &Offer, targets: &[KeyTarget], at: At, typed: &str) -> Vec<Choice> {
    match (at.sheet, at.cell, grid::line(draft, offer, at)) {
        (Sheet::Columns, grid::KIND, Some(DraftLine::Column(id))) => {
            let mut found: Vec<Choice> = Vec::new();
            for column in draft.columns().iter().filter(|column| column.id != id && !column.dropped) {
                let kind = &column.value.type_sql;
                let fits = !kind.is_empty() && kind.to_lowercase().starts_with(typed);
                if fits && found.len() < USED && found.iter().all(|choice| choice.label != *kind) {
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
            found.retain(|choice| choice.group == "In this table" || choice.label.to_lowercase().starts_with(typed));
            found
        }
        (Sheet::Columns, grid::TARGET, Some(DraftLine::Column(id))) => {
            let Some(column) = draft.column(id) else { return Vec::new() };
            let (kind, name) = (column.value.type_sql.as_str(), column.value.name.as_str());
            let alike = format!("{kind}, like {name}");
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
                if of.eq_ignore_ascii_case(kind) {
                    found.push(choice(&alike, &label, key));
                } else {
                    others.push(choice("Another type", &label, &format!("{of}, {key}")));
                }
            }
            found.extend(others);
            found
        }
        (Sheet::Keys, grid::KEY_TARGET, _) => targets
            .iter()
            .filter_map(|target| {
                let label = grid::target_label(draft, &target.schema, &target.table, &target.columns);
                let fits = label.to_lowercase().contains(typed) || full(target).to_lowercase().contains(typed);
                fits.then(|| choice("Points to", &label, if target.primary { "primary key" } else { "unique" }))
            })
            .collect(),
        (Sheet::Keys, grid::OVER, _) => {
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
                .map(|column| choice("Columns", &column.value.name, &column.value.type_sql))
                .collect()
        }
        (Sheet::Keys, grid::ON_DELETE, _) => grid::rules(offer)
            .into_iter()
            .filter(|(_, word)| word.to_lowercase().contains(typed))
            .map(|(_, word)| choice("On delete", word, ""))
            .collect(),
        (Sheet::Columns, grid::DEFAULT, Some(DraftLine::Column(id))) => grid::identity_word(draft, offer, id)
            .filter(|word| word.starts_with(typed))
            .map(|word| vec![choice("The database fills it", word, "numbered by the server")])
            .unwrap_or_default(),
        _ => Vec::new(),
    }
}
