//! The tables related to one table, from its keys: which side each stands on,
//! the keys between, what it is called, and its place, which it keeps.
//!
//! Not here: reading the keys (`read`), drawing them (`view`, `list`).

use std::collections::HashMap;
use std::sync::Arc;

use gpui_kit::SharedString;
use jnana_db::{ColumnInfo, ForeignKey};

/// A table: its schema and name, as the server spells them.
pub(crate) type Table = (String, String);

/// One related table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Related {
    pub table: Table,
    /// Its name; another schema than the tab's is named too.
    pub words: SharedString,
    /// Each key between the two: the columns that hold it and the columns it
    /// points to ("order_id, line_no").
    pub keys: Vec<(String, String)>,
}

impl Related {
    /// Tells it from every other table, whatever the names hold.
    pub fn id(&self) -> SharedString {
        table_id(&self.table)
    }
}

pub(crate) fn table_id((schema, name): &Table) -> SharedString {
    format!("{}:{schema}.{name}", schema.len()).into()
}

/// The order of places on each side, kept while the tab is open.
#[derive(Default)]
pub(crate) struct Places {
    out: Vec<Table>,
    into: Vec<Table>,
}

#[derive(Default)]
pub(crate) struct Relations {
    /// Tables it points to.
    pub out: Vec<Related>,
    /// Tables that point to it.
    pub into: Vec<Related>,
    /// Keys that point to the table itself.
    pub itself: Vec<(String, String)>,
}

/// `keys` between `table` and each other table, in the order first met.
fn grouped<'a>(table: &Table, keys: impl Iterator<Item = (&'a Table, &'a ForeignKey)>) -> Vec<Related> {
    let mut related: Vec<Related> = Vec::new();
    for (other, key) in keys {
        let pair = (key.from_cols.join(", "), key.to_cols.join(", "));
        match related.iter_mut().find(|r| r.table == *other) {
            Some(found) => found.keys.push(pair),
            None => {
                let words = if other.0 == table.0 { other.1.clone() } else { format!("{}.{}", other.0, other.1) };
                related.push(Related { table: other.clone(), words: words.into(), keys: vec![pair] });
            }
        }
    }
    related
}

/// Puts `related` in the places given before; the new ones follow in the order
/// they come in. `complete`: a table no longer there gives up its place.
fn placed(mut related: Vec<Related>, places: &mut Vec<Table>, complete: bool) -> Vec<Related> {
    if complete {
        places.retain(|place| related.iter().any(|r| r.table == *place));
    }
    for r in &related {
        if !places.contains(&r.table) {
            places.push(r.table.clone());
        }
    }
    related.sort_by_key(|r| places.iter().position(|place| *place == r.table));
    related
}

/// What `table` is related to. The tables it points to come in the order of
/// its `columns`; those that point to it with its own schema's first, then by
/// how often they were `opened`, then by name. `complete`: every schema's keys are in `into`.
pub(crate) fn arrange(
    table: &Table,
    columns: &[ColumnInfo],
    out: &[Arc<ForeignKey>],
    into: &[Arc<ForeignKey>],
    complete: bool,
    opened: &HashMap<Table, u64>,
    places: &mut Places,
) -> Relations {
    let column = |name: &str| columns.iter().position(|c| c.name == name).unwrap_or(usize::MAX);
    let mut outgoing: Vec<&ForeignKey> = out.iter().map(Arc::as_ref).filter(|k| k.to != *table).collect();
    outgoing.sort_by_key(|k| (k.from_cols.first().map_or(usize::MAX, |c| column(c)), k.name.clone()));
    let outgoing = grouped(table, outgoing.into_iter().map(|k| (&k.to, k)));

    let mut incoming: Vec<&ForeignKey> = into.iter().map(Arc::as_ref).filter(|k| k.from != *table).collect();
    // Its own schema's first: their keys are read first and take the places,
    // so the order is the same however the keys come in.
    incoming.sort_by_key(|k| {
        (k.from.0 != table.0, std::cmp::Reverse(opened.get(&k.from).copied().unwrap_or(0)), k.from.1.clone(), k.from.0.clone(), k.name.clone())
    });
    let incoming = grouped(table, incoming.into_iter().map(|k| (&k.from, k)));

    let itself = out.iter().filter(|k| k.to == *table).map(|k| (k.from_cols.join(", "), k.to_cols.join(", "))).collect();
    Relations { out: placed(outgoing, &mut places.out, true), into: placed(incoming, &mut places.into, complete), itself }
}
