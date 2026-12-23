//! The write card's content for one `table_edit` call (docs/PHASE32.md
//! section 8, board `edit-flow`): its title, and the call's changes by row as
//! the library's `DiffTable`, on its `WriteCard`.
//!
//! Not here: how the card looks and its menu (`jnana_ui::system::WriteCard`),
//! its keys (`CardKeys`, which the host wraps it in), when a write asks and
//! what an answer does (the table tools).

use std::collections::{BTreeMap, BTreeSet};

use gpui_kit::SharedString;
use jnana_ui::system::{DiffCell, DiffKind, DiffRow, DiffTable, WriteCard};

/// Why Allow is off when the user changed the tab while the card waited.
pub const USER_CHANGED: &str = "Your changes here are not committed. It can be allowed once you Commit or Roll back.";

/// One row the call changes.
#[derive(Debug, Clone)]
pub struct CardRow {
    pub kind: DiffKind,
    /// The row as it is shown, a value per table column (`None` is NULL);
    /// empty for a new row.
    pub values: Vec<Option<String>>,
    /// The columns the call sets, by index.
    pub set: BTreeMap<usize, Option<String>>,
}

/// "RaviBot wants to change 3 rows of public.orders on orders (Production)".
pub fn card_title(agent: &str, rows: usize, table: &str, connection: &str, production: bool) -> String {
    let noun = if rows == 1 { "row" } else { "rows" };
    let production = if production { " (Production)" } else { "" };
    format!("{agent} wants to change {rows} {noun} of {table} on {connection}{production}")
}

/// The columns the card shows: the key's, then any a row of the call sets.
pub fn card_columns(keys: &[usize], rows: &[CardRow]) -> Vec<usize> {
    let set: BTreeSet<usize> = rows.iter().flat_map(|r| r.set.keys().copied()).filter(|c| !keys.contains(c)).collect();
    keys.iter().copied().chain(set).collect()
}

fn cells(row: &CardRow, columns: &[usize]) -> Vec<DiffCell> {
    let shared = |v: &Option<String>| v.clone().map(SharedString::from);
    columns
        .iter()
        .map(|&c| {
            let shown = row.values.get(c).and_then(shared);
            match (row.kind, row.set.get(&c)) {
                (DiffKind::Insert, Some(new)) => DiffCell::Set(shared(new)),
                (DiffKind::Insert, None) => DiffCell::Default,
                (DiffKind::Edit, Some(new)) => DiffCell::Edit { old: shown, new: shared(new) },
                _ => DiffCell::Same(shown),
            }
        })
        .collect()
}

/// The card for the call's `rows` of a table with `columns`, keyed by `keys`.
/// The host adds `on_answer` (and `blocked`, with [`USER_CHANGED`]).
pub fn write_card(id: &str, title: String, columns: &[String], keys: &[usize], rows: &[CardRow], reason: String) -> WriteCard {
    let shown = card_columns(keys, rows);
    let names = shown.iter().map(|&c| SharedString::from(columns.get(c).cloned().unwrap_or_default())).collect();
    let table = rows.iter().fold(DiffTable::new(format!("{id}-changes"), names), |table, row| table.row(DiffRow::new(row.kind, cells(row, &shown))));
    WriteCard::new(id.to_string(), title).changes(table).reason(reason)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_card_names_the_rows_and_shows_the_key_and_what_is_set() {
        let row = |set: &[usize]| CardRow { kind: DiffKind::Edit, values: Vec::new(), set: set.iter().map(|&c| (c, None)).collect() };
        assert_eq!(card_columns(&[0], &[row(&[3]), row(&[2, 0])]), [0, 2, 3]);
        assert_eq!(card_title("RaviBot", 1, "public.orders", "shop", false), "RaviBot wants to change 1 row of public.orders on shop");
        assert!(card_title("RaviBot", 3, "t", "shop", true).ends_with("3 rows of t on shop (Production)"));
    }
}
