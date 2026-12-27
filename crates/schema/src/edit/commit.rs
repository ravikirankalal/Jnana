//! What was typed in a cell, put into the draft, or why it can't be kept.
//!
//! Not here: the open field (`typing`), what each cell takes (`grid`).

use jnana_db::alter::{ColumnDefault, Draft, DraftLine, ForeignRef, KeyKind, KeyTarget, LineId, Offer, OnDelete};

use super::grid::{self, At};

fn no_target(value: &str) -> String {
    format!("No key can point to “{value}”: it isn’t a table’s primary key or a unique column.")
}

/// The target called `label`, with the rules of `was`.
fn target(draft: &Draft, targets: &[KeyTarget], label: &str, was: Option<&ForeignRef>) -> Option<ForeignRef> {
    let found = targets.iter().find(|target| {
        grid::target_label(draft, &target.schema, &target.table, &target.columns).eq_ignore_ascii_case(label)
            || super::offers::full(target).eq_ignore_ascii_case(label)
    })?;
    Some(ForeignRef {
        schema: found.schema.clone(),
        table: found.table.clone(),
        columns: found.columns.clone(),
        on_delete: was.map(|was| was.on_delete).unwrap_or_default(),
        on_update: was.map(|was| was.on_update).unwrap_or_default(),
    })
}

/// "a, b desc" as the key's columns.
fn key_columns(draft: &Draft, value: &str) -> Result<Vec<(LineId, bool)>, String> {
    let named = |name: &str| {
        draft
            .columns()
            .iter()
            .find(|column| !column.dropped && column.value.name == name)
            .or_else(|| draft.columns().iter().find(|column| !column.dropped && column.value.name.eq_ignore_ascii_case(name)))
            .map(|column| column.id)
    };
    let mut columns = Vec::new();
    for part in value.split(',').map(str::trim).filter(|part| !part.is_empty()) {
        let (name, descending) = match named(part) {
            Some(_) => (part, false),
            None => match part.rsplit_once(' ') {
                Some((name, order)) if order.eq_ignore_ascii_case("desc") => (name.trim(), true),
                Some((name, order)) if order.eq_ignore_ascii_case("asc") => (name.trim(), false),
                _ => (part, false),
            },
        };
        let Some(id) = named(name) else { return Err(format!("The table has no column called “{name}”.")) };
        columns.push((id, descending));
    }
    Ok(columns)
}

/// Writes `value` into the cell at `at`. `had`: what the cell held.
pub(super) fn write(draft: &mut Draft, offer: &Offer, targets: &[KeyTarget], at: At, had: &str, value: &str) -> Result<(), String> {
    match grid::line(draft, offer, at) {
        Some(DraftLine::Table) => match at.cell {
            grid::TABLE_NAME if value.is_empty() && !draft.is_new_table() => return Err(format!("A table needs a name, so it is {had} again.")),
            grid::TABLE_NAME => draft.set_name(value),
            _ => draft.set_comment(value),
        },
        Some(DraftLine::Column(id)) => match at.cell {
            grid::NAME if value.is_empty() => return Err(format!("A column needs a name, so it is {had} again.")),
            grid::NAME => draft.set_column_name(id, value),
            grid::KIND if value.is_empty() => return Err(format!("A column needs a type, so it is {had} again.")),
            grid::KIND => match super::offers::not_whole(value) {
                Some(missing) => return Err(format!("{value} needs {missing}, so it is {had} again.")),
                None => draft.set_column_type(id, value),
            },
            grid::DEFAULT => {
                let identity = grid::identity_word(draft, offer, id).is_some_and(|word| word.eq_ignore_ascii_case(value));
                draft.set_default(
                    id,
                    match value {
                        "" => ColumnDefault::None,
                        _ if identity => ColumnDefault::Identity(offer.identity.0),
                        expression => ColumnDefault::Expression(expression.into()),
                    },
                );
            }
            grid::TARGET if value.is_empty() => draft.set_points_to(id, None),
            grid::TARGET => {
                let was = match grid::foreign_of(draft, id).map(|key| &key.value.kind) {
                    Some(KeyKind::Foreign(to)) => Some(to.clone()),
                    _ => None,
                };
                let to = target(draft, targets, value, was.as_ref()).filter(|to| to.columns.len() == 1).ok_or_else(|| no_target(value))?;
                draft.set_points_to(id, Some(to));
            }
            grid::COMMENT => draft.set_column_comment(id, value),
            _ => {}
        },
        Some(DraftLine::Key(id)) => {
            let Some(kind) = draft.key(id).map(|key| key.value.kind.clone()) else { return Ok(()) };
            match (at.cell, kind) {
                (grid::OVER, KeyKind::Check(_)) => draft.set_check(id, value),
                (grid::OVER, _) => {
                    let columns = key_columns(draft, value)?;
                    draft.set_key_columns(id, &columns);
                }
                (grid::KEY_TARGET, KeyKind::Foreign(was)) => {
                    let to = target(draft, targets, value, Some(&was)).ok_or_else(|| no_target(value))?;
                    draft.set_target(id, to);
                }
                (grid::ON_DELETE, KeyKind::Foreign(was)) => {
                    let rules = grid::rules(offer);
                    let Some((rule, _)) = rules.iter().find(|(_, word)| word.eq_ignore_ascii_case(value)) else {
                        let words: Vec<&str> = rules.iter().map(|(_, word)| *word).collect();
                        return Err(format!("On delete is one of: {}.", words.join(", ")));
                    };
                    // "refuse" is two rules to the server: the one it has stays.
                    let refuses = |rule| matches!(rule, OnDelete::NoAction | OnDelete::Restrict);
                    if !(refuses(*rule) && refuses(was.on_delete)) {
                        draft.set_on_delete(id, *rule);
                    }
                }
                (grid::KEY_NAME, _) => draft.set_key_name(id, value),
                _ => {}
            }
        }
        None => {}
    }
    Ok(())
}
