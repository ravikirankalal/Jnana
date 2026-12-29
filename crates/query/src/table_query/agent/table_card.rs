//! The write card's content for one `table_edit` call (docs/PHASE32.md
//! section 8, board `edit-flow`): its title, and the call's changes by row as
//! the library's `DiffTable`, on its `WriteCard`.
//!
//! Not here: how the card looks and its menu (`jnana_ui::system::WriteCard`),
//! where it stands and its keys (the parent, which wraps it in `CardKeys`),
//! when a write asks and what an answer does (the app's table tools).

use std::collections::{BTreeMap, BTreeSet};

use gpui_kit::SharedString;
use jnana_ui::system::{DiffCell, DiffKind, DiffRow, DiffTable, WriteCard};

/// Why Allow is off when the user changed the tab while the card waited.
pub(super) const USER_CHANGED: &str = "Your changes here are not committed. It can be allowed once you Commit or Roll back.";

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

/// What a card asks.
#[derive(Debug, Clone)]
pub struct AgentCard {
    pub agent: String,
    pub table: String,
    pub connection: String,
    pub production: bool,
    pub columns: Vec<String>,
    /// The key columns, by index.
    pub keys: Vec<usize>,
    pub rows: Vec<CardRow>,
    pub reason: String,
}

/// "RaviBot wants to change 3 rows of public.orders on orders (Production)".
fn title(card: &AgentCard) -> String {
    let AgentCard { agent, table, connection, .. } = card;
    let rows = card.rows.len();
    let noun = if rows == 1 { "row" } else { "rows" };
    let production = if card.production { " (Production)" } else { "" };
    let all = |kind: DiffKind| card.rows.iter().all(|r| r.kind == kind);
    let (verb, of) = if rows > 0 && all(DiffKind::Delete) {
        ("delete", "of")
    } else if rows > 0 && all(DiffKind::Insert) {
        ("add", "to")
    } else {
        ("change", "of")
    };
    format!("{agent} wants to {verb} {rows} {noun} {of} {table} on {connection}{production}")
}

/// Columns besides the key shown so a row being deleted can be recognised.
pub(in crate::table_query) const RECOGNISE: usize = 4;

/// The columns the card shows: the key's, then any a row of the call sets,
/// and for a delete the first few others of the table's `total`.
fn shown_columns(keys: &[usize], rows: &[CardRow], total: usize) -> Vec<usize> {
    let mut set: BTreeSet<usize> = rows.iter().flat_map(|r| r.set.keys().copied()).filter(|c| !keys.contains(c)).collect();
    if rows.iter().any(|r| r.kind == DiffKind::Delete) {
        set.extend((0..total).filter(|c| !keys.contains(c)).take(RECOGNISE));
    }
    keys.iter().copied().chain(set).collect()
}

fn cells(row: &CardRow, columns: &[usize]) -> Vec<DiffCell> {
    let shared = |v: &Option<String>| v.as_deref().map(|v| SharedString::from(jnana_db::stand_in_words(v).to_string()));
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

/// `card` as the library's `WriteCard`; the caller adds `on_answer`.
pub(super) fn write_card(id: &str, card: &AgentCard) -> WriteCard {
    let shown = shown_columns(&card.keys, &card.rows, card.columns.len());
    let names = shown.iter().map(|&c| SharedString::from(card.columns.get(c).cloned().unwrap_or_default())).collect();
    let table = card.rows.iter().fold(DiffTable::new(format!("{id}-changes"), names), |table, row| table.row(DiffRow::new(row.kind, cells(row, &shown))));
    WriteCard::new(id.to_string(), title(card)).changes(table).reason(card.reason.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_card_names_the_rows_and_shows_the_key_and_what_is_set() {
        let row = |set: &[usize]| CardRow { kind: DiffKind::Edit, values: Vec::new(), set: set.iter().map(|&c| (c, None)).collect() };
        assert_eq!(shown_columns(&[0], &[row(&[3]), row(&[2, 0])], 4), [0, 2, 3]);
        let delete = CardRow { kind: DiffKind::Delete, ..row(&[]) };
        assert_eq!(shown_columns(&[0], &[delete], 9), [0, 1, 2, 3, 4]);
        let card = |rows, production| AgentCard { agent: "RaviBot".into(), table: "t".into(), connection: "shop".into(), production, columns: Vec::new(), keys: vec![0], rows, reason: String::new() };
        assert_eq!(title(&card(vec![row(&[1])], false)), "RaviBot wants to change 1 row of t on shop");
        assert!(title(&card(vec![row(&[1]), row(&[2])], true)).ends_with("2 rows of t on shop (Production)"));
    }
}
